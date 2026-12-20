# ABI reference

This page describes the current `crates/abi` contract. Numbers are part of the
wire ABI; changing one requires updating both the service and its client.

## Common message and rights contract

`ABI_VERSION = 1`. Every `Message` contains six `u64` words and four
capability handles. `flags` bits 12–15 are the four-cap move mask
(`message_cap_move(index)`). A moved capability is removed from the sender only
after all destination slots and rights have been pre-validated; failure rolls
back the whole call. Handles encode a 16-bit slot and 16-bit generation.

The rights bits are `READ`, `WRITE`, `EXECUTE`, `GRANT`, `MANAGE`, `MAP` and
`ACK`. Capability derivation is stable across task tables, so revoke invalidates
stale descendants rather than relying on a slot number alone.

## Protocol numbers

| Protocol | Number | Main owner |
| --- | ---: | --- |
| `CONSOLE` | 1 | Serial console service (PL011 or 16550) |
| `BLOCK` | 2 | VirtIO block service |
| `FILESYSTEM` | 3 | MFS1 service |
| `PROCESS` | 4 | init/procman |
| `TIME` | 5 | init/proc/time endpoint |
| `GUI` | 6 | windowd, built-in clients and Mica GUI |
| `SSH` | 7 | reserved protocol namespace |
| `SCRIPT` | **8** | Mica script broker |
| `NETWORK` | **9** | netd and its clients |
| `DATABASE` | **10** | resident EL0 `db` service |
| `SERVICE` | **11** | init service supervisor |
| `APPLICATION` | **12** | init native application manager |
| `IDENTITY` | **13** | init account and SSH authorization manager |

The script, network and database numbers are intentionally distinct: Mica sends
process operations through `SCRIPT`, data-plane DNS/TCP/UDP operations go
through `NETWORK` to netd, and SQL requests go through `DATABASE` to `db`.

## Syscalls and process operations

The stable syscall numbers relevant to this release are:

```text
ThreadStartEx   30   structured launch from init
ClockRealtime   31   PL031-backed Unix seconds
IpcTryCall      32   immediate, capability-free asynchronous request
IpcPollReply    33   consume the current task's asynchronous reply
NotificationPoll 34 consume notification bits without blocking
ServiceStatus   35  init-only InfoV1 snapshot
ServiceStop     36  init-only service termination
VirtualMap      37  reserve anonymous virtual memory
VirtualUnmap    38  release a complete anonymous reservation
VirtualProtect  39  change a complete reservation's read/write rights
VirtualStats    40  write virtual_memory::StatsV1
VirtualResize   41  grow or shrink a complete reservation in place
ThreadStartNative 42 init-only filesystem ELF snapshot launch
VirtualCommit   43  materialize a writable heap/anonymous byte range
NetworkInterfaceInfo 44  netd-only indexed MAC/link/epoch/MTU/PCI information
IpcPeer         45  PID of the caller awaiting the current task's IPC reply
IpcTryRecv      46  take one queued request on a readable owned endpoint
SleepUntil      47  suspend the calling task until an absolute monotonic deadline
NotificationWaitMasked 48  wait for matching bits on a readable notification
GuiRotate              49  select a mobile orientation and present the full frame
MobileTask             50  inspect, freeze, thaw or reclaim a mobile GUI client
```

The earlier syscall range includes `ClockNow=18`, `ThreadStart=13`,
`ThreadStatus=20`, `ThreadKill=21`, `SystemStats=24`, `NetReceive=27`,
`NetSend=28`, and `RandomFill=29`. `NetReceive`/`NetSend` are capability- and
task-gated; only netd may use the raw network-device path.

`process::Operation` is:

```text
Spawn=1  Wait=2  List=3  Kill=4  MemoryPool=5  SpawnScript=6
```

`SpawnScript=6` allocates a 16-page script session region and prepares the
Mica launch. `ThreadStartEx=30` accepts both the original `ThreadLaunchV1`
(six caps) and `ThreadLaunchV2` (the same six entries plus command frame, event
frame and dedicated GUI endpoint). Init is the only caller; the accepted
profile is `THREAD_PROFILE_MICA` and the program must be the bootfs `mica`
image. V2 is transactional: validation, capability installation and rollback
cover all nine entries. Ordinary application slots begin at
`process::FIRST_APPLICATION_PID = 14` and there are sixteen slots.

`time::Operation` is `Sleep=1`, `Uptime=2`, `Realtime=3`. The TIME endpoint
currently serves Sleep/Uptime; `Realtime=3` is represented in the ABI and
Mica/TLS obtain the trusted wall clock directly with syscall 31. The PL031
driver returns seconds only when the value is at least the kernel's minimum
valid Unix time; otherwise `ClockRealtime` returns `NotSupported`.

## Asynchronous IPC and service recovery

If a synchronous `IpcCall` cannot hand off directly, its endpoint queues
the caller's task index in FIFO order. The queue has one slot per system
task. Each blocked task can occupy at most one slot, with its message stored
in the task's existing request buffer. A full queue returns `Busy`. Timeout
or caller exit removes the entry without changing the order of survivors.
Receive checks the deadline again before staging capability transfer and
skips expired or undeliverable requests. Service exit wakes both queued
callers and callers waiting for a reply with `Io`.

`IpcTryRecv(endpoint, message)` has the same receive permissions, message
validation and capability-transfer rules as `IpcRecv`. It returns `Busy` if
there is no deliverable queued call and never parks the receiver. An untransferable
queued request returns its error to the sender. Each server has **one** current
caller across all endpoints. A second receive before replying returns
`Invalid`. Use `ipc_reply` to finish a request before polling a different
endpoint. It relies on `IpcReplyRecv` committing a reply before evaluating an
expired receive deadline. Asynchronous `IpcTryCall` still requires an already
waiting receiver.

`SleepUntil(deadline_ns, flags)` uses the monotonic clock. A past or zero
deadline returns immediately. With flags zero, the scheduler counts the task
as blocked until the first deadline check at or after the deadline. This is
the contract of `sleep_until`. No notification bits are consumed.

`ipc_wait_until` sets `SLEEP_WAKE_ON_IPC` (1). An already queued synchronous
call on any owned endpoint prevents sleep. A later call wakes the waiting
server and leaves the message queued for `IpcTryRecv`. The check and transition
to sleep share the scheduler lock, closing the race with the last poll. The
server still selects which endpoint to process first. Other flags return
`Invalid`. Both helpers retry `Busy` if no alternate task can run.

Console opcode 3 (`ReadLineChunk`) returns up to 32 bytes. Word 0 is the length,
words 1–4 contain the little-endian payload and word 5 is the status. Reading
stops after CR or LF, at the capacity limit or when the UART is empty. An empty
read reports `Busy`. Single-byte opcode 2 remains available to interactive programs.

`PollInterrupt` (opcode 4) checks up to 32 fresh bytes for Ctrl+C. It returns
the byte 3 in word 0 on success, or `Busy` if no interrupt was observed. It
queues ordinary bytes for the next single-byte or line read. Once 1024 bytes
are queued it stops pulling from the UART until a reader makes room.

`IpcTryCall` accepts only messages without transferred caps. It returns `Busy`
unless the endpoint owner is receiving and the caller's single reply slot is
empty. Acceptance wakes the server without blocking the caller. `IpcPollReply`
returns `Busy` while pending, `NotFound` without a request, and consumes a ready
reply only after a successful copy to the caller. An invalid output pointer
retains the reply. Server termination completes the slot with `Io`. Caller
termination detaches the reply; abandoned moved result caps are reclaimed.
`NotificationPoll` requires `READ`, consumes available bits, and returns `Busy`
when empty.

`NotificationWaitMasked(handle, deadline_ns, mask)` requires `READ` and a
nonzero mask. It atomically consumes and returns the intersection of the
pending bits and the mask. Other bits remain available to other waiters.
A signal covering disjoint masks can wake more than one task. Overlapping bits
go to the first matching waiter. A zero deadline waits indefinitely. An expired
deadline returns `TimedOut` without consuming any bits. The user runtime takes
`(handle, mask, deadline_ns)`. Existing wait and poll calls select all bits.

`SERVICE_ENDPOINT` (87/1) is held by init, shell and Terminal. Protocol 11 uses
`List=1`, `Restart=2`, `Stop=3`, with service PID in word 0. List returns PID,
state, start count, last exit status, administrative hold, and operation status
in words 0–5. Init itself cannot be stopped or restarted. Other applications
receive no management endpoint. Syscalls 35/36 remain init-only. `InfoV1`
includes version, PID, state, program, starts, startup/online times and exit
status. States are stopped, starting, online, stopping and quiesce-failed.

## Anonymous virtual memory

Syscall 37 receives `[address, bytes, rights]` and returns a base address.
Address zero selects a free region; explicit addresses must be inside
`0x0400_0000..0x4000_0000`. Length and address must be page aligned. Each task
can reserve 32 regions and 4,096 anonymous pages (16 MiB), in addition to its
legacy heap reservation. Rights are `READ=1` or `READ|WRITE=3`; anonymous
executable pages are unsupported. Overlap returns `Busy`, quota exhaustion
`NoMemory`, and region-table exhaustion `NoSpace`.

Physical pages are zeroed and allocated on first access, including validated
syscall-buffer access. An unsatisfied demand fault terminates its task with
`NoMemory`; invalid access and write protection remain faults. Syscalls 38/39/41
operate on the complete reservation identified by its base. Shrinking releases
discarded pages; growth preserves existing data and reserves zero-filled new
pages. Conflicting growth leaves the original region unchanged. Exit, fault and
kill release all resident anonymous and heap pages, including page tables.

`StatsV1` reports reserved/resident pages, region count, page budget, fault count
and physical allocation failures. Reserved and budget counts include the
ordinary 1 MiB heap and the extra 32 MiB MFS/database/netd heap when present. The
user allocator uses anonymous reservations when its initial heap cannot satisfy
an allocation and releases those reservations on deallocation.

`VirtualCommit` takes an arbitrary writable byte range inside one heap or
anonymous reservation. It checks the complete physical-page requirement under
the scheduler lock before materializing the range. `NoMemory` leaves the
mapping unchanged. User-rt commits allocation storage before returning it, so
fallible Rust allocations can report physical exhaustion without a subsequent
write fault. Application allocations preserve 64 physical pages for core
service recovery.

The user allocator tracks the contiguous committed prefix of its fixed heap.
Unmapping batches at most 32 resident frames, invalidates translations and
then returns those frames to the allocator.

`DebugWrite=19` additionally accepts mode 3 (argument 2), restricted to the
console service, for arbitrary byte output under the shared UART print lock.
This preserves binary/UTF-8 fragments and prevents byte-level interleaving with
kernel diagnostics. Normal application diagnostic writes remain UTF-8.

## Native application protocol 12

`APPLICATION_ENDPOINT` (89/1) is held by init, shell and Terminal. `Command=1`
receives a UTF-8 command of at most 512 bytes in cap 0's 4 KiB shared frame.
Init maps it temporarily and returns at most 4 KiB of text in that frame;
reply word 0 is output length and word 5 is operation status. The source frame
remains with the caller. Ordinary and native applications receive no installer
or service-management endpoint. `ROOT_FILESYSTEM_FRAME` (88/1) is private to
init/MFS at VA `0x0063_0000`.

`ThreadStartNative=42` receives image pointer, byte length, program identifier,
additional anonymous-page budget, and permission bits. Init is the only caller.
The image is copied into a kernel scratch buffer under the scheduler lock,
validated, and copied into an independent application image. ELF size is at
most 1 MiB, with load segments bounded by the architecture's image window;
only target-compatible `ET_EXEC` static ELF is accepted. Interpreter/dynamic
tables and writable executable segments are rejected. No filesystem, network
or process-control cap is inherited. Permission bits `RANDOM=1` and
`SYSTEM_INFO=2` grant only the respective read capability. Profile 2 identifies
native applications; an image named after a core service still occupies an
ordinary application slot and never receives service boot grants.

## Filesystem and script sessions

Filesystem operations are `Stat=1`, `List=2`, `Read=3`, `Write=4`, `Mkdir=5`,
`Sync=6`, `Open=7`, `Fsync=8`, `Rename=9`, `Unlink=10`, `Close=11`,
`WriteAtomic=12`, `ReadRange=13`, `Stats=14`, `WriteRange=15`,
`Replace=16`, `Append=17`, `Copy=18`, `Chmod=19`, `Chown=20`, `Attributes=21`,
`MountImage=22`, `Unmount=23`, `FormatImage=24`, and `MountList=25`.
The shell, graphical terminal and network configuration client use a 25-second
budget for synchronous filesystem calls, allowing for both ten-second flushes
of a pending commit. Formatting an image retains its 120-second budget.
The desktop file browser uses short, retriable reads to remain responsive.
Script registration uses `0x100` and unregistration `0x101`;
requests carry `MICAFS01`, and the exact trusted CA read carries `MICACA01`.

`Append` accepts an absolute UTF-8 path and bytes in the normal filesystem
shared frame (word 0: path length; word 1: data length). It creates an absent
file or appends at the current EOF inside one serialized service request;
directories and missing parents fail without changing existing content. Path
and data together must fit 4 KiB. New files use a durable Put; existing files
use a durable Patch at EOF. `WriteRange` uses word 2 for its byte offset,
preserves surrounding bytes and allows extension at EOF (no holes). Both
operations commit prior buffered mutations and return after the new transaction
is durable, without rewriting the complete file. Ordinary `Write` remains
buffered until fsync/sync/maintenance. The token-authenticated Mica file API is
unchanged.

`Copy=18` receives source path and destination path in the shared frame and
publishes one file mutation. An existing destination is rejected. This avoids
rewriting the full growing destination for every 4 KiB installer chunk; fsync
is still required for durability.

`Chmod=19` uses word 2 for an octal permission value (`0..0o777`). `Chown=20`
packs uid in word 2 bits 0–31 and gid in bits 32–63. The absolute path is in the
usual shared payload. Changes are buffered and fsync/sync makes them durable.
The fixed channel is trusted; script broker requests cannot invoke Chmod/Chown.
`Attributes=21` returns a 48-byte `AttributesV1` in the shared payload: version,
mode, uid, gid and four Unix-second timestamps (created, modified, accessed,
changed). Missing RTC time is zero; read access uses noatime. Ordinary Stat
retains type/size in words 0–1, adding mode in word 2, packed owner in word 3
and modification time in word 4.

VFS management uses `MountImage=22`, `Unmount=23`, `FormatImage=24` and
`MountList=25`. Mount uses the image path as the primary payload and the mount
point as its secondary bytes; word 2 is 0 for RW or 1 for RO. Unmount uses the
mount point as its primary path. Format uses the new image path and word 2 for
3–8 MiB; it refuses existing files. List returns UTF-8 rows in the shared frame
and their length in word 0. These operations are on the fixed administrative
channel, not the script broker. A cross-volume rename returns `NotSupported`;
open descriptors, backing-image mutation and mounted namespace changes return
`Busy`; read-only mutation returns `AccessDenied`.

Stats uses its primary path to select the containing filesystem (an empty path
selects root), returning the unchanged `FilesystemStatsV1` layout. The path must
exist. VFS mount/configuration and image-flush semantics are in `docs/mfs1.md`.

`script::SessionHeaderV1` is version 1 with magic `MICA`:

```text
region: 64 KiB / 16 pages at VA 0x0058_0000
inline source: 16 KiB (file mode carries only manifest prefix/path)
policy area: 3,840 bytes
stdin/argv ring: 8 KiB
stdout and broker scratch: 32 KiB
modes: EVAL=1, FILE=2, REPL=3
events: INPUT=1, OUTPUT=2, EXIT=4, GUI=8
GUI flag: FLAG_GUI_SESSION=8 (file mode only)
```

The session region is per process. MFS and netd map it only while servicing a
token-authenticated request, then unmap it. The CA bundle is fetched from the
exact MFS path `/.system/certs/ca-bundle.derpack` with `MICACA01`; it is not a
shared GUI/FrameRegion data source.

## Identity protocol 13

`Command=1` transfers a 4 KiB command frame and word 0 length (at most 512).
`AuthorizeSsh=2` uses words 0..3 for the zero-padded 32-byte account name and
cap 0 for the raw 32-byte Ed25519 key in the SSH shared frame. It is SSHD-only
and returns a PID-bound cookie in word 0 and UID in word 1. `DropCredential=3`
invalidates the cookie in word 0. `SessionAccepted=4` records a login only after
SSHD's transport has verified the signature and accepted a channel.

Fixed filesystem/process requests from SSHD carry their cookie in word 3;
script filesystem word 3 continues to be the script token. Script registration
is init-only and word 0 supplies the registered UID. Filesystem descriptors are
bound to IPC peer and UID. Net/service/app/SQL administrative brokers consult
the same immutable snapshot. The physical serial shell is trusted root even
when account storage is corrupt, so it can repair the store. See
[accounts and recovery](identity.md).

## Database protocol 10

The database protocol is a deliberately small MicroSystem contract. It is
served by the resident EL0 `db` service through `DATABASE_ENDPOINT` (86/1),
with the shell as the current client. Requests use protocol `DATABASE=10` and
carry `SHARED_FILESYSTEM_FRAME` (25/1) in capability slot 0. The frame is a
single 4 KiB request/response area; request word 0 is the UTF-8 SQL byte length
and `Execute` accepts at most 4,096 bytes. `Ping=1` checks the endpoint and
`Execute=2` executes one statement. One optional trailing semicolon is allowed;
additional statements are rejected.

The supported SQL subset is:

```text
CREATE TABLE name (column INTEGER|TEXT|BOOL|BOOLEAN [PRIMARY KEY|NOT NULL], ...)
DROP TABLE name
INSERT INTO name [(column, ...)] VALUES (literal, ...)
SELECT *|column, ... FROM name [WHERE predicate [AND predicate ...]]
UPDATE name SET column=literal [, ...] [WHERE predicate [AND predicate ...]]
DELETE FROM name [WHERE predicate [AND predicate ...]]
```

Identifiers are ASCII letters/underscore followed by ASCII letters, digits or
underscore, with a 63-byte limit. Keywords are case-insensitive. Literals are
signed decimal integers, single-quoted text (a doubled quote escapes a quote),
`TRUE`, `FALSE` and `NULL`. Predicates support `=`, `!=`, `<>`, `<`, `<=`, `>`
and `>=`, plus `IS NULL` and `IS NOT NULL`; only conjunction with `AND` is
supported. A table may have at most one primary-key column; `PRIMARY KEY`
implies `NOT NULL`, and explicit `NOT NULL` is supported. The limits are 32
tables, 32 columns per table, 1,024 bytes per text value, 256 KiB per snapshot,
and 4 KiB for the complete response.

Joins, expressions, functions, `OR`, aggregates, ordering, grouping, limits,
offsets, subqueries, indexes, `ALTER TABLE`, foreign keys and explicit
transaction statements are outside this subset. This is not SQLite syntax or
API compatibility: the on-disk snapshot uses the `MSQLDB1\0` magic, version 1
and a CRC32C payload, not SQLite's file format.

### Request, response and tagged values

`DbResponseHeaderV1` is a 24-byte `repr(C)` header at the start of the shared
frame:

```text
magic=SQL1  version=1  kind  columns  rows  reserved
affected_rows  payload_bytes
```

`kind` is `Command=1`, `Rows=2` or `Error=3`. `reply.words[0]` is the total
response bytes and `reply.words[1]` is the affected-row or row count; the
status is in `reply.words[5]`. A command response has no payload and reports
`affected_rows`. An error response carries its UTF-8 message in the payload
and returns a non-OK status.

For a row response, the payload first contains one column descriptor per
column: `u8 name_bytes`, the UTF-8 name, then the `SqlType` byte (`1=Integer`,
`2=Text`, `3=Bool`). Values follow in row-major order, each beginning with a
tagged value byte:

| Tag | Encoding |
| ---: | --- |
| `0` | `Null`, no payload |
| `1` | `Integer`, signed little-endian `i64` |
| `2` | `Text`, little-endian `u16` byte length followed by UTF-8 bytes |
| `3` | `Bool`, one byte `0=false` or `1=true` |

The header and payload together must fit in the 4 KiB frame. A mutating
statement executes against a cloned database, encodes a complete snapshot, and
is committed only after MFS1 has written and fsynced
`/.system/db/main.db.tmp`, replaced it with `/.system/db/main.db`, and fsynced
the final path. `SELECT` is read-only. There is no multi-statement transaction
or SQLite transaction compatibility.

At startup, a missing snapshot creates an empty database, but a CRC failure or
unknown snapshot version returns `Corrupt` and does not reset the database.

## Boot capabilities used by Mica, netd, SSH and DB

The fixed boot handles are:

| Handle | Slot/gen | Object | Rights in client |
| --- | ---: | --- | --- |
| `NETWORK_DEVICE` | 58/1 | raw `NetworkDevice` | netd `READ|WRITE` only |
| `NETWORK_ENDPOINT` | 60/1 | netd endpoint | Mica/init `WRITE`; netd `READ` |
| `NETWORK_MEMORY_POOL` | 61/1 | netd pool | netd `MANAGE` |
| `SCRIPT_SESSION_REGION` | 63/1 | script region authority | init/Mica launch |
| `SCRIPT_IO_NOTIFICATION` | 64/1 | script notification | Mica `READ|WRITE` |
| `SCRIPT_FILESYSTEM_ENDPOINT` | 65/1 | script FS endpoint | broker wiring |
| `SCRIPT_NETWORK_ENDPOINT` | 66/1 | script net endpoint | broker wiring |
| `SCRIPT_RANDOM_SOURCE` | 67/1 | random source | Mica `READ` |
| `SCRIPT_SYSTEM_DATA` | 68/1 | system info | optional Mica `READ` |
| `SSH_NETWORK_ENDPOINT` | 69/1 | SSH↔netd endpoint | sshd `WRITE`, netd `READ` |
| `SCRIPT_BROKER_ENDPOINT` | 70/1 | init script broker | Mica process calls |
| `SSH_FILESYSTEM_FRAME` | 71/1 | SSH/MFS payload frame | MFS/sshd only |
| `SHARED_FILESYSTEM_FRAME` | 25/1 | MFS filesystem payload frame | MFS/shell/db |
| `DATABASE_FILESYSTEM_FRAME` | 87/1 | database filesystem payload frame | MFS/db only |
| `NETWORK_FILESYSTEM_FRAME` | 90/1 | network configuration payload frame | MFS/netd only |
| `IDENTITY_SNAPSHOT` | 91/1 | atomic account/credential snapshot at 0x005d0000 | init write; core brokers readonly; no grant |
| `IDENTITY_ENDPOINT` | 92/1 | account administration and SSH authorization | init read; shell/Terminal/SSHD write |
| `CONSOLE_RX_NOTIFICATION` | 93/1 | optional AArch64 PL011 input readiness | serial shell `READ` only |
| `GUI_CONFIG_ENDPOINT` | 54/1 | init↔windowd client registry | init `WRITE`; windowd `READ` |
| `SCRIPT_GUI_COMMANDS` | 72/1 | 64 KiB GUI command FrameRegion | Mica GUI `READ|WRITE|MAP` |
| `SCRIPT_GUI_EVENTS` | 73/1 | 4 KiB GUI event Frame | Mica GUI `READ|WRITE|MAP` |
| `SCRIPT_GUI_ENDPOINT` | 74/1 | dedicated windowd endpoint | Mica GUI `WRITE` |
| `GUI_DYNAMIC_ENDPOINT_BASE` | 75..82 | windowd endpoint slots | one slot per dynamic client |
| `DATABASE_ENDPOINT` | 86/1 | resident `db` endpoint | shell `WRITE`; db `READ` |

Bit 0 of `CONSOLE_RX_NOTIFICATION` tells the serial shell to retry its
console read. Waiting arms the receive interrupt and checks the FIFO again.
The notification can coalesce multiple bytes or be stale. The console service
retains exclusive access to the input bytes. A missing handle or a timeout
leaves the bounded polling path available.

The Mica task itself receives the session region, notification,
`FILESYSTEM_ENDPOINT` (write), `NETWORK_ENDPOINT` (write), `RANDOM_SOURCE`
(read), and an optional `SYSTEM_INFO` (read). A GUI session additionally
receives the command frame, event frame and dedicated endpoint above. No Mica
session receives `NETWORK_DEVICE`, MMIO, block, IRQ, framebuffer, GPU BAR or
input-device capabilities. MFS/Shell payload and SSH payload frames are
separate from block DMA frames.

## Mobile profile

`MICROSYSTEM_MOBILE=1` or `2` selects an AArch64 build at 360×800 or
720×1600. `gui::DISPLAY.oriented(true)` swaps physical width and height,
recomputing XRGB8888 stride without changing page count. Logical dimensions
are 360×800 or 800×360. The mobile GUI pool holds 1,792 pages. Active service
slots are 0, 5, 1, 2, 3, 12, 4, 11 and 6.

Only windowd may present a readable framebuffer region of the configured
size. Syscall 49 takes `[region, landscape, 0, 0, 0, 0]` and synchronously
presents a completely redrawn frame. Landscape is 0 or 1. Desktop returns
`NotSupported`. On mobile, syscall 25 takes
`[region, x, y, width, height, landscape]`. The four rectangle fields are
physical pixels, all zero for a full frame. Wrong orientation, malformed
rectangles, overflow and out-of-bounds updates return `Invalid`. The desktop
presentation contract is unchanged. The runtime remembers orientation only
after a successful mode change. The first mobile frame sets the mode even
after a windowd restart.

The bundled Editor and Reader have separate GUI sessions. Private event
`MobileEdit=10` carries verb, operand, sequence, selection start, selection
end and zero. Byte offsets must fall on UTF-8 boundaries. For replacement
or deletion the host converts the half-open selection to scalar offsets for
Mica. Reply `MobileNote=14` carries window ID, byte count, byte offset of
the caret, sequence, result and zero. Each exchange owns one command payload.
Reader replies must preserve the supplied snapshot. Neither script has a
document path capability.

On the mobile windowd endpoint, filesystem operations `0x110..0x114`
list IDs, read a note, save a note, get preferences and set preferences.
Operations `0x115..0x117` read, save and clear the private draft. Request
words 0–4 contain ID, base version, byte offset, total length and user epoch.
Draft word 5 packs cursor bytes in the low 32 bits and scroll row in the
high 32 bits. Read replies carry document ID and packed position in words
3–4. Word 5 of the reply carries status. Preferences use bits 0–5 for
Chinese input, reduced motion, three-button navigation, large text, muted
Notes and muted Files. The otherwise unused terminal page carries up to
4 KiB at a time. Saves publish only after the final chunk, atomic replacement
and synchronization. See the [interaction guide](mobile-0.2.md) for limits,
recovery and compatibility.

Mobile 0.3 adds managed applications `Capture=6` and `Review=7`. They receive
`MobileEdit` with words [verb, input bytes, sequence, 0, 0, 0] for start (20),
import (21) or export (22). The `MobileNote` reply is [window ID, data bytes,
view bytes, sequence, result, 0]. The command buffer concatenates UTF-8 data
(up to 4,096 bytes) and view text (up to 512). Export data is a proposed
replacement. Only system UI may confirm the write. See [Mica SDK 1](mobile-sdk.md).

The mobile filesystem broker uses `0x120..0x12c` for info, stage, rollback,
abort, uninstall, start, confirm, private save, grant, revoke, read, write
and inspect, in that order. Requests carry [slot, token, PID, argument,
user epoch, metadata]. Replies carry [bytes, version, rights, schema, extra,
status]. The first preferences request from a new windowd sets word 5 to
`NEW_SHELL` to discard transient grants and trials. MFS verifies the package
again at staging, binds the script to the kernel peer at launch, and checks
the user epoch and live session at each access. Grants specify one document
and mode. Writes also check the base revision. See the [0.3 guide](mobile-0.3.md)
for the supported policy and restart behavior.

Mobile 0.4 reserves syscall 50 for mobile windowd. Arguments are
`[pid, launch_token, operation, info_ptr, 56, 0]`. Init passes the nonzero
registration token in `ThreadLaunchV2.arguments[0]` to bind a dynamic GUI
client to a specific launch. Operations 0 through 3 inspect, freeze, thaw
and reclaim. The 56-byte `InfoV1` reports state, blockers, memory and
scheduler counters. A busy freeze returns `Busy` without claiming success.
Reclaim requires a frozen client. See the [freeze contract](mobile-freeze.md)
for pending IPC, expiry and PID reuse. Desktop builds return `NotSupported`.

The mobile broker accepts `SUSPEND_SYNC` (0x118) from windowd under the
current operator epoch. It acknowledges only after MFS sync succeeds.
Windowd waits for pending work before issuing the barrier. An error or
preparation timeout cancels suspend. A late reply cannot darken the screen.

## GUI protocol 6

`gui::VERSION=1` fixes a 1024×768 XRGB8888 desktop. A command FrameRegion is
64 KiB and an event Frame is 4 KiB. `PresentHeaderV1` carries a sequence,
command length, payload hash and up to 16 damage rectangles. Windowd validates
UTF-8, bounds, clip, command count (4,096), text bytes (48 KiB) and all payload
bytes before atomically replacing the current display list; an invalid request
returns `Invalid` without changing the previous list. Validated damage
rectangles bound redraws, merged at up to 60 Hz. The six command kinds are
`Clear`, `FillRect`, `StrokeRect`, `Text`,
`Icon` and `SetClip`.

Each registered endpoint owns up to four windows. `Present`, `SetTitle` and
`QueryGeometry` use `words[0]` for the window ID; `WindowAction` uses `words[0]`
for the action and `words[1]` for the window ID. Zero selects the first owned
window for legacy clients. An explicit ID must belong to that endpoint.
Sequences and retained display lists are independent for each window. Events
carry the target window ID; closing one window does not unregister the client.

`ClipboardWrite=12` reads `words[0]` UTF-8 bytes (0–4096) from the command payload
at offset 512. Invalid lengths or UTF-8 leave the previous clipboard intact.
`ClipboardRead=11` writes the current clipboard into that payload and returns
its byte length in reply `words[0]`. The shared command frame is mapped RW in
windowd; these operations complete synchronously before the client reuses it
for Present. Clipboard operations do not modify retained scenes or sequences.

For `Text` commands, `argument` selects monospace (0), label (1), button
(2) or field (3) rendering. ASCII editing advances by 9 pixels and wide glyphs
by 18. The work area begins at (0, 30) and measures 1024×658. Client content
starts 2 pixels in from the left and below the 32-pixel title bar.

`MonitorSample=13` on the monitor events endpoint returns free frames (low
32 bits), CPU count (bits 32–47), runnable and blocked counts (8 bits each)
in word 0. Words 1–4 hold kernel heap used and total bytes, interrupt count
and IPC call count. Word 5 is the status. The monitor retains its SystemInfo
grant. Windowd computes rates from samples and elapsed monotonic time.

The event ring has `PointerMove`, `PointerButton`, `PointerWheel`, `Key`,
`TextInput`, `Focus`, `Configure`, `Expose` and `CloseRequested`. Pointer moves
may be dropped when full. Button, key, configure, expose and close events use
bounded backpressure. The producer publishes the head and the consumer returns
the tail with release ordering. The peer uses acquire loads. Cursors wrap at the
largest complete multiple of the 126-slot capacity that fits in a u32.
`EventConsumed` remains available to synchronous clients. Acknowledgements
cannot move backwards or past the published head. `script::EVENT_GUI` signals the
ring. The interpreter waits only for that bit. Its launcher waits for file/eval
completion or exit on the shared notification. The GUI config
endpoint (54/1) is write-owned by init and read-owned by windowd; each dynamic
client gets one identity-bound endpoint, and the desktop supports eight dynamic
clients, with four windows each, in addition to the three built-in windows
(35 total). The GUI memory pool allows 1,536 pages, covering scanout, retained
scenes, staging and the input dictionary.

The partial-Present contract is bounded through user-rt, kernel, GPU and windowd.
The marker `partial-present=true rect=WxH+X,Y` records the first partial region.
Its exact geometry depends on input and sample timing. The compositor can
submit up to six disjoint regions per frame. Input is batched at 16 events.

## x86_64 user entry

Services and applications start with the SysV calling convention. Their fourth
entry argument is in `rcx`, including the flag that tells a restarted device
manager to reuse the existing transport. Syscall argument four remains in
`r10`. The kernel arranges any application arguments beyond the sixth on the
callee-aligned user stack before mapping the initial register arguments.
Restoring an interrupted thread preserves its saved registers.

## Topology and address-space numbers

The generated bootfs has 25 entries: 24 static ELF files and `etc/services`.
`SERVICE_COUNT` is 13 and the service order is:

```text
init console block mfs shell devmgr windowd terminal files monitor sshd netd db
```

The serial manifest starts `devmgr,console,block,mfs,db,shell,netd,sshd` and
the serial readiness mask reports `ready=8/8 online=8/8`. A detected
VirtIO-GPU/input device additionally starts `windowd,terminal,files,monitor`,
enables all 13 service slots and reports `ready=13/13 online=13/13`. Service
address spaces use ASIDs `0x20..0x2c`. Dynamic application slots begin at PID
14 and are separate from these service slots.

The kernel heap is 64 MiB. Each ordinary task has a 64 KiB stack and a
1 MiB demand-backed user heap. MFS, database and netd have a 32 MiB demand-backed heap;
windowd may map the large-window VA for GUI `FrameRegion` mappings without
receiving that heap backing. The ordinary image window is `0xe0000` bytes
(`0x100000` on x86-64).

## Compatibility boundary

The ABI has no stable contract for dynamic linking, arbitrary on-disk ELF
execution, unrestricted network sockets, or low-level TLS. In particular,
`network::Operation::TlsConnect=12` and Mica `net.tls_connect` remain
`NotSupported`; trusted HTTPS is implemented by the Mica runtime above netd
TCP. See [docs/mica.md](mica.md) for language, policy, TLS and command details.
