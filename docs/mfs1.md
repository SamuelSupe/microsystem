# MFS1

The build seeds assets with `mfsctl seed IMAGE SOURCE DEST`: identical bytes
preserve the existing file and its timestamps without appending a transaction.
`put` continues to perform an explicit write. `mfsctl gc IMAGE` compacts an
offline image using the same crash-safe GC used by the filesystem service.

MFS1 is the project filesystem served by the resident EL0 `mfs` service over
the EL0 block service. The format remains version 1 with explicit feature bits.
An earlier 64 MiB resilience test image had this `make fsck` result:

```text
MFS1 clean generation=2544 transactions=2381 entries=24 used_blocks=11898
```

The tuple is from `target/unified-mfs1-resilience-fsck.log`; the corresponding
unified acceptance log is `target/unified-mfs1-resilience-final.log`.

## On-disk contract

The EL0 block driver submits each 4 KiB page as one data descriptor spanning
eight consecutive 512-byte sectors. Capacity checks cover the end of the entire
page. Cache hits can finish in a bounded poll, followed by an interrupt wait
with a deadline. The watchdog starts after publication and the bounded poll.
It allows three seconds for a page transfer and ten for a flush, which may
need to drain many previous writes. The driver rechecks the used index after
reading the clock so a descheduled issuer can still observe a completion.
A real timeout exits the driver and requires controller recovery before any
DMA buffer can be reused. MFS1 still waits for the data flush before publishing
the new superblock and waits for its separate flush before acknowledging a
commit. The on-disk format is unchanged.

- block size is 4 KiB and a segment is 256 blocks;
- feature bit 0 is segment layout, bit 1 is segment directory, bit 2 enables
  range-write records and bit 3 enables attributes (`0xf` for newly written
  images). Unknown bits are rejected; older readers must refuse unsupported bits;
- metadata has two superblock copies. Each copy has an independent CRC32C,
  generation/head validation and a complete replay check; the newest
  replay-verified copy is selected;
- records also carry CRC32C over their complete encoded record blocks;
- directory entries are ordered `(segment index, used blocks)` records, with up
  to 128 complete 1 MiB segments represented;
- records do not cross segment boundaries; `Padding=6` fills a segment tail;
- `Patch=7` carries a file path, byte offset and replacement bytes. It preserves
  surrounding data and can extend EOF without creating a hole. Only a complete
  committed transaction changes the replayed file. GC computes a full state diff
  when removing a base record that retained patches depend on;
- `Attributes=8` stores uid/gid, mode (`000`–`777`), birth/access/modification/change
  times as Unix seconds. Old images receive root-owned `644` files and `755`
  directories with unknown times (zero). Overwrites/range writes preserve owner,
  mode and birth time, updating modification/change time from the RTC. Reads use
  noatime. Rename/GC retain attributes, including root-directory attributes;
- old feature-0/feature-1 images migrate to the directory layout on the first
  write, while the mount path can replay them read-only;
- operations are ordered through record/data/superblock stages and `fsync`
  commits the named path before returning.

Transactions that fit a segment are padded before they start if necessary. This
keeps independent small transactions from joining successive GC victims through
boundary-spanning commits. Large multi-segment transactions remain indivisible.

The dual superblocks are metadata redundancy, not data-block error correction.
`fsck` independently audits both checksum-valid copies and their full replays.
If only one copy is healthy it reports degraded metadata and exits non-zero;
the payload and records are not silently treated as repaired.

`fsync` failure returns `Err` without losing or reordering the dirty mutation
list. Retry replays the original sequence. A path sync commits the prefix through
the last mutation affecting that path. Internal GC sees only committed data,
so it cannot recursively publish the still-buffered suffix. `WriteAtomic` stages the temporary
file, then uses one `replace_file` transaction containing `Remove(target)` and
`Rename(temp,target)`, followed by a durable final fsync. At each of the four
fault points (write/data flush/superblock write/superblock flush), remount sees
either `target=old,temp=new` or `target=new,temp=absent`; retry ends at
`target=new,temp=absent`. Renaming a directory into its own descendant is
rejected before any dirty mutation is queued.

Single-path lookup walks dirty mutations backwards once for both the node
and its attributes. Reversing a rename updates the search path iteratively,
keeping stack use independent of the number of pending renames. Directory
listing scans the committed prefix directly when clean and materializes a
bounded vector of paths when dirty. Before a directory name grows, MFS1
checks each surviving descendant against the 255-byte path limit, including
the mount prefix. An overflow returns `NameTooLong` before queuing the move.

Consecutive writes to the same file may replace a trailing `Put` and its
attributes. Consecutive attribute updates to the same path also coalesce.
The first intervening operation on a different path ends the run, preserving
the prefix that a later path-specific `fsync` can commit. Within a single
`write_ranges` transaction, contiguous ranges can share a segment-sized
`Patch` record. Overlapping ranges remain ordered so later bytes win.
The file service copies borrowed read slices directly into the caller's
frame and transfers ownership of the buffer used for `Copy`. These changes
use the existing disk format and commit protocol.

The public FileService operation numbers are `Stat=1`, `List=2`, `Read=3`,
`Write=4`, `Mkdir=5`, `Sync=6`, `Open=7`, `Fsync=8`, `Rename=9`, `Unlink=10`,
`Close=11`, `WriteAtomic=12`, `ReadRange=13`, `Stats=14`, `WriteRange=15`,
`Replace=16`, `Append=17`, `Copy=18`, `Chmod=19`, `Chown=20`, `Attributes=21`.
Both shells expose `chmod MODE PATH` (octal) and `chown UID:GID PATH`, and `stat`
shows owner, mode and modification time. These administrative operations use the
fixed filesystem channel; script sessions do not acquire those operations.
Account-based access enforcement belongs to the identity implementation.
`WriteRange` and existing-file `Append`
commit only the changed bytes, after durably committing prior buffered mutations.
Their successful return is durable; `Write`/`Copy` remain buffered until fsync,
sync or maintenance. New-file `Append` uses one durable Put. A directory,
missing parent, offset beyond EOF or allocation failure is rejected. Range
growth is capped at 64 MiB and available memory; files remain materialized in
the service heap. Request path plus data is capped at 4 KiB for fixed clients
and 32 KiB for script clients. Existing bytes are not copied into a growing
temporary buffer for each request. A failed disk operation can have committed
either snapshot; remount determines the durable outcome.
Script sessions have eight
session slots and sixteen file-descriptor slots per session. Script requests
are token-authenticated and capped at 32 KiB per broker transfer.

## VFS and mounted volumes

FileService routes normalized paths to the longest matching mount point. The
physical root filesystem can host up to four additional MFS1 volumes backed by
ordinary image files. `mkvol` creates a new 3–8 MiB image; existing files are
never reformatted. The image backend batches block writes until a flush, then
publishes all changed ranges in one parent transaction. Child data/metadata
flush boundaries remain distinct. This is a software loop-device path over the
existing block service, not additional physical-disk support.

```text
mkdir -p /volumes
mkdir -p /mnt/data
mkvol /volumes/data.img 4
mount /volumes/data.img /mnt/data
write /mnt/data/note hello
fsync /mnt/data/note
df /mnt/data
mount
umount /mnt/data
mount /volumes/data.img /mnt/data ro
```

`volume create/mount/unmount/list` are aliases; both shells use the same parser.
`df [path]` reports the filesystem containing that path. Listings return full
namespace paths, including nested mounts. Rename/replace across filesystems is
rejected; copy can use both. Mounted backing images cannot be overwritten, and
their containing directories cannot be renamed or removed. Mount points cannot
be renamed/removed while mounted. Unmount rejects open descriptors or mounted
children, syncs the child, then removes its persisted entry. Read-only mounts
reject content and attribute changes.

`/.system/volumes.mounts` stores `IMAGE<TAB>POINT<TAB>rw|ro` rows in dependency
order. Mount commits its parent directory before publishing the configuration.
Successful mount/unmount returns after configuration fsync. A final I/O error
can leave the staged runtime configuration active; query `mount` to inspect it,
and reboot selects a complete old/new disk snapshot. Invalid or unavailable
stored mounts emit line-numbered diagnostics and preserve access to the root
filesystem. `make test-vfs` uses an isolated disk copy to qualify two mounted
volumes, restart recovery, metadata, prefix boundaries and read-only behavior.

## Crash and I/O campaign

The 2026-10-06 range regression verifies that a 4 KiB update of a 4 MiB file
writes at most eight blocks, preserves surrounding bytes, extends EOF, rejects
holes and survives remount/GC. Four write positions with I/O errors, short
writes and torn sectors, plus two flush positions, expose only complete old or
new range contents. These are host block-device fault tests; QEMU evidence is
recorded separately in the runbook.

The host resilience campaign executes 10,024 seeded-randomized, deterministic
cases from seed `0x4d46533143524153`. It uses a sparse volatile/durable block
model: writes
first affect volatile state, flush copies the selected state to durable state,
and a crash discards all remaining volatile writes. Every result records the
seed, case and event, so a failure is directly reproducible rather than being
an aggregate-only random result.

The four injected classes and triggered-case counts are:

| fault class | cases |
| --- | ---: |
| write I/O error | 1,668 |
| short write | 1,711 |
| 512-byte torn sector | 1,626 |
| flush I/O error | 5,019 |

Short writes and torn sectors are injected at the block-device write boundary;
the latter applies only a subset of 512-byte sectors. Read errors are also
injected and must be observable. The campaign checks that remount exposes only
a complete old or new snapshot, never a mixed record/data state. This is a
deterministic host fault model; it is not a claim that QEMU emulates every
physical disk failure mode.

## Offline metadata verification and repair

`mfsctl fsck IMAGE` runs the dual-copy checksum and full-replay audit. A
degraded `1/2` result is an error and points to `mfsctl repair IMAGE`.

`mfsctl repair IMAGE` is offline and intentionally limited to one action: copy
the only fully replay-verified superblock over one checksum-invalid stale
mirror, flush it, then re-audit both copies. Before writing, the scanner covers
the whole image and rejects any later `Commit` or ambiguous record. It also
rejects latest-superblock corruption, double corruption, read I/O errors and
record ambiguity; those paths do not write anything. A healthy `2/2` image is
left unchanged.

The CLI repair gate preserves payload bytes. Active-latest corruption and
double-corruption rejection both keep the original payload SHA unchanged. The
repair operation is therefore metadata mirror healing only; it is not general
data recovery and does not reconstruct corrupted data blocks or ambiguous
records.

## GC and recovery

Replay consumes records in transaction order. New writes can transfer ownership
of their buffers and range reads can borrow the requested slice. The filesystem
service copies out the returned bytes while the mount is still borrowed.
CRC32C uses the same Castagnoli checksum as the database.

GC groups segments that share transactions by scanning record headers. For
two adjacent groups containing only full replacements of the same file, the
older group can be reclaimed without rereading its extents. Each group must
begin with an offset-zero Put and include attributes. Mixed paths, patches
and renames use replay of the retained directory. A victim that leaves an
invalid intermediate replay is skipped, even if an appended state diff could
recreate the final bytes. Device and allocation errors are propagated.

GC starts below 15% free space and runs until at least 25% free. The directory
GC chooses a low live-block/capacity victim, writes a new candidate directory
and seals it with the dual-superblock protocol. Zero-live components return
without a full copy. Normal service operation uses a 1 s writeback interval
and online GC; block DMA and filesystem payload frames are physically
separate.

The final `make test` sequence passed normal migration, powercut token
recovery, the transaction/GC QEMU cuts, and the 10,024-case host campaign.
Those QEMU KILL stages are deliberate fault-injection fixtures; they do not
claim coverage of real hardware power loss, every sealed GC stage, arbitrary
extent interleavings or unbounded directory sizes. The final evidence is in
`target/unified-mfs1-resilience-final.log` and
`target/unified-mfs1-resilience-fsck.log`.

## Shell-visible chain

The resident shell exercises `mkdir`, `write`, `open`, `read`, `fsync`, `sync`,
`stat`, `readdir`, `rename`, `unlink` and `close`, then reads the persistent
`/boot-proof` value after restart. Mica's `fs.*` wrappers use the same endpoint
with path permissions; the TLS trust bundle is read through the exact MFS path
`/.system/certs/ca-bundle.derpack` using the trusted-read marker.

MFS remains a bounded research format, not a POSIX filesystem: there is no
permissions/ownership model, journaling API beyond the fixed transaction
stages, arbitrary disk expansion, or general concurrent client contract.
