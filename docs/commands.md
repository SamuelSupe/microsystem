# MicroSystem command guide

[Back to MicroSystem](../README.md) · [简体中文](commands.zh-CN.md) · [Runbook](runbook.md) · [Mobile](mobile-0.4.md)

Run Make commands from the repository root with the `orbstack` Docker context.
Check it with `docker context show`. The examples use AArch64. Switch architectures
with `make ARCH=riscv64 run` or `make ARCH=x86_64 gui`. Enter commands in
`text` blocks at the guest serial prompt. Use `shutdown` to power off.
Available services and permissions depend on the profile and account.

## Serial shell and files

```sh
make run
```

The shell filesystem commands accept absolute paths or paths relative to `cd`.
Both short forms and the
explicit `fs` namespace are accepted. They include `ls/list`, `cat/read`, `stat`,
`touch/create`, `cp`, `write`, `append`, `mkdir`, `rmdir`, `mv/rename`,
`rm/remove/unlink`, `fsync`, and `sync`. File transfers are bounded by
the 4 KiB filesystem shared frame.

Whole file arguments can use single or double quotes. Try `write "work notes" "hello"`,
`append "work notes" " world"`, and `grep "hello world" "work notes"`.
Quoting does not add escapes, expansion or concatenation. `append` creates a
missing file and appends in one serialized service request. Use `fsync` or `sync`
for durability. `mv file directory` moves into the directory and refuses to
overwrite an existing target.

The serial shell also offers `help`, `pwd`, `cd`, `echo`, `clear`,
`history`, `ps`, `kill`, `wait`, `uptime`, `sleep`, `date`, `free`, `sysinfo`,
additional file commands including `head`, `tail`, `wc`, `hexdump/xxd`, `grep`,
`find`, `tree`, `du`, and `df`, network `curl`, `nslookup`, `netstat`, and `net`,
program commands `run` and `mica`, and system commands `exit`, `shutdown`,
`poweroff`, and `reboot`. `fs <command>` exposes the filesystem namespace with
the same aliases. `head/tail -n N`, `mkdir -p`, `cp -r`, and `rm -r` are bounded
options.

## SQL database

```text
sql CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)
sql INSERT INTO users VALUES (1, 'Alice')
sql SELECT * FROM users WHERE id = 1
```

The supported subset covers `CREATE`, `DROP`, `INSERT`, `SELECT`, `UPDATE`, and
`DELETE` with `INTEGER`, `TEXT`, `BOOL`, `NULL`, primary-key, and `NOT NULL`
semantics. Each statement is limited to 4 KiB and each mutating statement is
committed as one bounded MFS1 snapshot transaction at `/.system/db/main.db`.
The database has a global budget of 4,096 rows. A corrupt or unavailable
snapshot leaves the service online for `Ping` but disables SQL execution rather
than silently replacing the database.
The full wire contract and storage boundary are documented in
[`docs/abi.md`](abi.md) and [`docs/architecture.md`](architecture.md).
The database uses its own MSQLDB1 format.

## HTTP requests

The serial shell provides a bounded curl-like HTTP client. It supports
GET over HTTP/HTTPS, `-i`/`--include`, `-s`/`--silent`, and atomic `-o`/
`--output` to an absolute MFS path.

```text
curl -i https://example.com/
curl -s -o /data/response https://example.com/
```

It performs GET only through the `net.browse` broker. HTTP is plaintext, while
HTTPS uses the trusted TLS path with certificate, hostname, and time checks.
Responses are limited to 32 KiB. Console output must be UTF-8, and `-o` writes
an absolute MFS path atomically with fsync. Raw TCP/UDP, POST/PUT/PATCH/DELETE,
and the low-level TLS broker are outside this command's boundary.

## Services, accounts and recovery

The GUI Terminal and serial shell share the filesystem parser, aliases, quoted
arguments, working-directory path resolution and MFS broker behavior. GUI
Terminal also provides application `ps`, `kill`/`wait`, system/time/history
commands, `netstat` and power control through its bounded frame. DNS, curl, SQL
and Mica execution use the serial shell.

Both shells support `service list`, `service status NAME`, `service stop NAME`
and `service restart NAME`. Init supervises service recovery with dependency
ordering and bounded retries. Terminal `sleep`/`wait` run asynchronously and
can be interrupted with Ctrl+C while desktop input remains active. Native
process capacity is 16. User heaps and anonymous regions are demand-backed.
The allocator can grow beyond its initial heap and reclaim large allocations.
Run `make test-perf` for a repeatable QEMU measurement of desktop startup,
idle IPC calls, eight write-and-fsync operations and a verified storage restart.
See the [measurement notes](desktop-performance.md) for the workload and results.
Use `MICROSYSTEM_BENCH_SSH=1 make test-perf` to include idle CPU use and command
latency in a live SSH session. See the [system comparison](system-performance.md).

Run `make test-recovery` for service recovery and command cancellation on an
isolated disk. `make test-flush` checks slow and stalled disk flushes, remount,
readback, and offline consistency. `make test-soak` repeats atomic writes,
native program execution and network recovery. Set `MICROSYSTEM_SOAK_ROUNDS=240`
for a longer run. The full maturity implementation is tracked in
[the working ledger](../.workflow/os-maturity/plan.md).

Accounts, roles, per-user file/process permissions, public-key management,
SSH host-key rotation and local audit are described in [identity.md](identity.md).
Use `user list`, `whoami`, `user add alice operator`, `user key-add alice HEX`,
`user switch alice` and `user audit`. Run its isolated-disk gate with
`make test-identity`. The serial console is trusted root. Remote login is key-only.

## Install and roll back a static ELF

```text
app install example v1 /.system/examples/native/counter.elf 64 stats
app run example
app update example v2 /.system/examples/native/counter.elf 64 all
app rollback example
app info example
```

Versions carry an ELF checksum and capability policy. `64` allows 64 additional
anonymous pages above the initial 1 MiB heap. `stats` grants system counters,
and `all` grants system counters and randomness. The manager supports 16 native
process slots, checks installed data before launch, and preserves running
images during updates. `app exec /absolute/program.elf` runs an unregistered
static image with the default memory budget and no information caps.

## Desktop and Mica

Mica GUI applications support four independent windows, a shared UTF-8 clipboard
and dictionary Pinyin composition (Ctrl+Space). Ctrl+A then Ctrl+C/X/V edits
text-input selections. Terminal uses Ctrl+Shift+C/V for its current input line.
Run the repeated multi-window, clipboard and Chinese-input gate with
`make test-desktop`. See [desktop contracts](gui.md) for limits and the
editable dictionary.

Run the GUI profile. The QEMU command prints the VNC/QMP endpoints. The default VNC port is `5900`.

```sh
make gui
```

Try the following Mica commands in the serial console. The examples using
`--gui` need the desktop profile.

```text
mica -e 'print(40 + 2)'
mica --gui --timeout 86400s --allow gui.window /mica/gui-counter.mica
mica --gui --timeout 86400s --allow gui.window --allow net.browse \
  --allow fs.write:/data \
  /.system/examples/mica/browser.mica -- https://example.com/
```

The Reader follows up to eight HTTP(S) redirects. Clicking Save atomically writes
the raw response (up to 32,512 bytes) below `/data`. Page links remain same-origin.
