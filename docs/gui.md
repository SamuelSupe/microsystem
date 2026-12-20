# GUI profile

The following desktop contract applies to the default build. The separate
[Mobile 0.4 profile](mobile-0.4.md) supports 360×800 and 800×360 logical
canvases at integer scale 1 or 2. It starts nine services. Windowd presents
the lock screen before any application registers. The tablet provides one
absolute pointer. The two bundled Mica clients, Editor and Reader, have
separate sessions. Both use windowd's MicroUI controls for navigation, focus,
scrolling and text layout. Home, notifications, settings and the keyboard
live in windowd. See the [mobile ABI](abi.md#mobile-profile) for rotation
and the private client protocol. The 企业应用 catalog launches signed
[Mica apps](mobile-sdk.md) one at a time. Windowd owns the document picker,
consent, write preview, revocation and all installation controls. Leaving
the app ends the foreground grant.

In 设置 → 电源, windowd shows background resource counters and controls for
[freeze and reclaim](mobile-freeze.md), [leased transfers](mobile-jobs.md)
and virtual suspend. The input poll interval increases from 2 ms to 12 ms
after two seconds without input, then to 40 ms when dark. Screen off allows
leased work to continue. Suspend first drains clients and syncs storage.
Both paths wake to the lock screen.

The GUI profile is enabled when the VirtIO-GPU, keyboard and tablet devices are
present. It starts all `SERVICE_COUNT=13` resident services with ASIDs
`0x20..0x2c`; the serial readiness mask remains `8/8`. The service-slot order
is `init console block mfs shell devmgr windowd terminal files monitor sshd netd
db`; the serial manifest starts `devmgr,console,block,mfs,db,shell,netd,sshd`,
and GUI adds `windowd,terminal,files,monitor`. The image contains 25 bootfs
entries (24 static ELFs plus `etc/services`). Dynamic application slots have
capacity sixteen and begin at PID 14. The desktop is fixed at 1024×768 XRGB8888
and is presented through windowd's EL0 VirtIO-GPU path. On x86_64, the GUI
profile sets `-vga none` so VNC and QMP both display the VirtIO scanout
instead of the Q35 firmware console.

## Device and capability boundary

Terminal commands use asynchronous IPC: while a command waits or sleeps,
windowd continues processing input, window movement and redraws. Ctrl+C
interrupts `sleep` and `wait` through a notification bit for the current
command. A sleeping command waits until its deadline or cancellation.
Cancelling `wait` leaves the child running and its exit status available
to a later waiter. Only one Terminal command is
outstanding; the next prompt appears after its reply or a service failure.
Restarted built-in clients register again and retain their desktop window ID.
Restarting windowd also restarts its clients and terminates old script windows.
Both Terminal and serial shell expose `service [list|status|restart|stop] [NAME]`.
They also expose `app list/info/install/update/rollback/run/exec` for filesystem
native images. Installed versions have checksums, an additional anonymous-page
budget and explicit random/stat capability grants. Native stdout uses the serial
diagnostic channel; Terminal reports its PID and installation result.

Windowd owns the scanout and its GUI memory pool. `devmgr` owns the PCI/BAR,
queue, DMA and IRQ setup; applications do not receive any of those
capabilities. Mica GUI sessions receive only a 64 KiB command `FrameRegion`, a
4 KiB event `Frame`, a script notification carrying `script::EVENT_GUI`, and a
dedicated GUI endpoint. The endpoint is registered by init and bound to the
session PID/token; a message cannot forge its client identity. The framebuffer,
GPU BAR, input queues, DMA, IRQ and raw device syscalls remain inaccessible.

The interpreter reads the event ring before blocking on `EVENT_GUI`. The
serial and SSH launchers wait independently for completion or exit. Moving
the pointer or focusing a window therefore leaves its launcher asleep.
If the interpreter exits unexpectedly, init signals exit during reclamation.

There are three built-in clients (Terminal, Files and Monitor) and up to eight
dynamic Mica clients. Each dynamic client owns up to four windows, for a desktop
capacity of 35 windows. Each window has its own display list, sequence, root and
focus; widgets cannot be shared across windows. Closing a window releases its
widgets and scene. Ending a client unregisters its endpoint and reclaims all its
windows and command/event resources; slots can be reused.

For clicks and key presses pending at the same input poll, the click establishes
focus before the shortcut is delivered. The desktop test submits a click on the
second field and Ctrl+A in a single QMP request, then checks that pasting
replaces its contents.

The desktop clipboard stores up to 4,096 bytes of UTF-8 text for the current
windowd session. Mica exposes `gui.clipboard.read()` and `.write(text)`; focused
text inputs use Ctrl+A followed by Ctrl+C/X/V. Terminal uses Ctrl+Shift+C to copy
its current input line and Ctrl+Shift+V to paste a single line. Ctrl+C retains
command cancellation. Clipboard content is shared across GUI clients and is
cleared when windowd restarts; it is not persisted to disk.

Ctrl+Space toggles basic Pinyin composition. Letters build a preedit string;
Left/Right choose among up to eight candidates, 1–8 choose directly, Space/Enter
commits, Backspace edits, and Escape cancels. A focus change discards preedit.
The overlay displays preedit and candidates using Unifont. The bounded TSV
dictionary at `/.system/input/pinyin.tsv` contains `pinyin<TAB>text` rows and can
be edited and fsynced, then loaded by restarting windowd. It is limited to under
16 KiB, eight candidates per key and eight characters per candidate; missing or
invalid UTF-8 files use the bundled basic dictionary. This is a deterministic
dictionary input method; prediction, learning and complex text shaping remain
outside its contract. Ctrl+Shift+U hexadecimal Unicode entry remains available
when Pinyin is disabled. Terminal input, deletion and rendering now preserve
UTF-8 character boundaries.

### Desktop launchers

The centered Dock has five 64×64 hit targets. From left to right, the icon
centers are Terminal (376, 728), Files (444, 728), Monitor (512, 728), Reader
(580, 728) and Editor (648, 728). Their application IDs are 1 through 5.
The `Icon` drawing command paints a validated display-list primitive. Only the
launcher handles app activation. Clicking a built-in icon focuses/restores its
existing window. Reader and Editor clicks send only the enum application id
over the init-owned `GUI_LAUNCH_ENDPOINT` (capability slot 84); init selects the
fixed script path, manifest and entry policy for that id. Windowd deduplicates
active and pending launches, so a repeated click does not create another
session. Init binds a dynamic registration's application id in registration
word 3, and rejects unknown/non-launchable ids. The effective Mica permissions
remain the manifest ∩ launcher `--allow` ∩ entry-policy intersection.

The fixed mappings are deliberately narrow: Reader runs the bundled browser
example with `gui.window`, unscoped `net.browse` and `fs.write:/data`; Editor
runs the bundled editor with `gui.window`, `fs.read:/data` and
`fs.write:/data`, passing `/data/note.txt`. The window server cannot supply an
arbitrary script path or policy through this endpoint. Closing a
launcher-created window follows the same `CloseRequested` and endpoint-reclaim
lifecycle as any dynamic Mica client; a subsequent click can reuse the slot.

### Visual presentation

![Desktop captured from the AArch64 guest](assets/microsystem-vnc.png)

Windowd draws the mountain and lake background from a row-indexed, run-length
encoded image generated at build time. The top 30 pixels hold the active tasks,
account, input method and UTC clock. The bottom 80 pixels are reserved for the
Dock. Maximizing a window uses the remaining 1024×658 area. The 32-pixel title
bar contains close, minimize and maximize/restore controls. Drag the lower-right
grip to resize a normal window. Select a minimized window in the top strip to
restore its previous state, including maximization. Alt+Tab cycles focus.

The Terminal starts with a dark command area, the guest architecture and
shortcut hints. Files opens `/.system/examples/mica` and lists real directories
and file sizes through MFS. Click a place, folder or file to navigate. The wheel
and arrow keys scroll, Enter opens the selection, Backspace or Escape goes up,
and F5 refreshes. Text previews are limited to the first 4 KiB. The viewer
reports binary data, missing entries and access errors. Switching desktop
identities clears the previous selection and preview.

Monitor obtains a sample from its own SystemInfo capability about once a second
while visible. It displays free physical memory, kernel heap use, CPU and
thread counts, interrupts and an IPC rate history. The first sample is a total.
A transient miss keeps the last reading for less than three seconds. A longer
gap resets the history until the service responds again.

Windowd uses embedded antialiased ASCII masks for labels, values and monospaced
text. [Font sources and regeneration](../assets/fonts/README.md) describe the
offline inputs. The retained Mica controls use the same fonts and focus colors.
The top strip reserves a target for each task and gives spare space to longer
titles. Rendering, hover and click handling use the same bounds. Long captions
preserve a suffix. Pinyin choices can occupy a second row.

The Terminal command surface is `ls/list [path]`, `cat/read <path>`,
`stat <path>`, `touch/create <path>`, `cp <source> <destination>`,
`write <path> <text>`, `append <path> <text>`, `mkdir <path>`, `rmdir <path>`,
`mv/rename <source> <destination>`, `rm/remove/unlink <path>`, `fsync <path>`
and `sync`, plus the extended viewing and recursive options shared with the
serial shell. `pwd` and `cd` maintain a terminal-local working directory;
relative paths, `.` and `..` resolve against it. Whole arguments may be enclosed
in single or double quotes, for example `append "work notes" " and more"`.
Quotes do not perform escaping, expansion or concatenation. `mv file directory`
moves to `directory/basename(file)` and refuses to overwrite an existing target.
`ps` lists application PIDs, names, running/exited states and exit statuses
through the process broker; `free`/`sysinfo` show system counters. Terminal also
supports `kill`, `wait`, time/history commands, `netstat`, logout and system
power commands. DNS, curl, SQL and Mica execution require the serial shell.
Terminal sends filesystem requests through its dedicated
`TERMINAL_FILESYSTEM_ENDPOINT` and the `GUI_TERMINAL_COMMANDS` 4 KiB shared
frame; the MFS broker maps that frame at a terminal-only path boundary, separate
from block DMA and other filesystem payload frames. Each command is limited to
512 bytes and replies/output to 4 KiB, with the console viewport following the
newest lines. The serial shell and GUI terminal share the same filesystem
parser and aliases. The GUI prompt starts on a separate line even when a
file's content has no trailing newline; this does not modify the file itself.

The compositor tracks damage from the old and new window bounds, title
changes, pointer movement and live samples. Overlapping regions merge
transitively. Up to six separated regions can be presented independently.
Small updates share a transfer when their bounding box fits in 1,024 pixels
(4 KiB at XRGB8888). This keeps a short cursor move together even during a
separate Monitor refresh. Larger groups also merge if the bounding rectangle
adds at most 25% overdraw. The compositor skips covered backgrounds and
unrelated windows, display lists and glyphs. When the displayed memory, CPU
count and heap gauge stay the same, the regular Monitor layout refreshes
only the IPC, thread and interrupt section. Each input batch processes up
to 16 events.

## GUI wire contract

GUI is `protocol::GUI = 6`, version 1. `ThreadLaunchV1` remains accepted for
non-GUI Mica sessions; GUI uses compatible `ThreadLaunchV2` with three appended
capability slots. The GUI command frame contains a `PresentHeaderV1`, at most
4,096 validated commands, 48 KiB of text and 16 damage rectangles. Windowd
validates the complete UTF-8/title/payload/hash/coordinate/clip/command stream
before atomically replacing the client's display list. Invalid Present requests
return `Invalid` and leave the previous display list intact. Refresh is merged
and capped at 60 Hz; validated damage rectangles bound the redraw region.

The six drawing commands are `Clear`, `FillRect`, `StrokeRect`, `Text`, `Icon`
and `SetClip`. Events in the SPSC ring are `PointerMove`, `PointerButton`,
`PointerWheel`, `Key`, `TextInput`, `Focus`, `Configure`, `Expose` and
`CloseRequested`. The producer publishes each complete event with a release
store. Mica reads it with acquire ordering and returns the slot through the
shared tail. Older clients may still send `EventConsumed`. A full queue drops
pointer moves and counts them. Buttons, keys, text, configure, expose and close
use bounded backpressure. A blocked text commit is retried before later input.

The window server supplies focus, stacking, window controls and Alt+Tab.
Client coordinates are relative to the clipped client area. The first partial
Present depends on the first damaged region. The acceptance check requires a
positive in-bounds rectangle smaller than a full frame. The renderer reports
`damage-merge=true local-window-damage=true command-cull=true glyph-cache=2way input-batch=16`.

Windowd loads `/.system/fonts/unifont-17.0.05.ufb` into a bounded 128-entry,
2-way set-associative glyph cache. If the runtime font cannot be loaded it falls back to the built-in ASCII
font and replacement glyphs. This cache bound changes no GUI wire, capability,
security or resource limit.

## Mica GUI API

`mica --gui --timeout 86400s` requires a file path; GUI `-e` and GUI REPL are rejected. The file
must declare `--!allow gui.window`. Effective permission is the intersection of
the script manifest, launcher `--allow` rules and the entry-point policy (the
SSH maximum is `/.system/ssh/mica-policy`). Without a GUI device/windowd,
launch returns `NotSupported`. The timeout parser accepts `1ms` through `24h`;
non-GUI Mica is hard-capped at 60 seconds, while GUI file sessions may use the
full 24-hour budget.

```lua
--!mica 1
--!allow gui.window
local gui = require("gui")

local label = gui.label { text = "Count: 0" }
local app = assert(gui.window { title = "Counter", width = 420, height = 260 })
app:set_root(gui.column {
    padding = 16,
    gap = 12,
    children = {
        label,
        gui.button {
            text = "Increment",
            on_click = function()
                label:set_text("clicked")
                app:invalidate()
            end,
        },
        gui.text_input {
            placeholder = "Type here",
            on_submit = function(text) label:set_text(text) end,
        },
    },
})
app:run()
```

The module provides `window`, `label`, `button`, `text_input`, `checkbox`,
`list`, `scroll`, `row`, `column`, `spacer` and `canvas`. Window methods are
`set_root`, `set_title`, `invalidate`, `present`, `run` and `close`; `present()`
synchronously submits a dirty retained frame before returning. Widgets expose
`set_text`, `set_checked` and `set_items`. Interactive widgets support
`on_click`, `on_change`, `on_submit` and `on_select` callbacks. Row/column/scroll
use bounded integer flex layout (`padding`, `gap`, fixed dimensions and
`grow`). A `Scroll` container handles bounded wheel scrolling but is not itself
a focus/click target. `List` and `Canvas` own their own client clips; `Canvas`
commands remain limited to the same six validated drawing commands.

Callbacks can also be attached after construction with
`widget:set_callback("click"|"change"|"submit"|"select", function)`, or
cleared by passing `nil`. The callback values remain in the GUI host's GC roots
while the event loop yields.

Callbacks are ordinary Mica closures: captured state remains available across
successive GUI events, which is used by the Reader's navigation/history
controller.

A Mica script can own four top-level windows, each with its own widget tree.
`window:run()` handles events for all of them and returns when its window
closes. Closing any one window releases its widgets for reuse. On the last
`CloseRequested`, init allows two seconds for cleanup before terminating a
nonresponsive session.

Focused `text_input` widgets support caret movement with Left/Right and
Home/End, UTF-8 character deletion with Backspace/Delete, and Ctrl+A to select
the whole field. Typing replaces a whole-field selection; clicking a field
focuses it and places the caret at the end. Tab moves focus and Enter submits.
Ctrl+C and Ctrl+X copy and cut a whole-field selection. Ctrl+V pastes from
the shared clipboard. Ctrl+Space toggles Pinyin composition and its candidate
list. Partial selection and pointer-positioned caret placement are unavailable.

The shipped `/.system/examples/mica/browser.mica` demonstrates a complete
single-window application assembled from these widgets. It uses a navigation
row, a save-path row, a list for paged document lines, and callback registration
through `widget:set_callback(name, function)`. The
browser remains subject to the same bounded-window, bounded-widget and exact
`gui.window` permission contract; it does not add a browser-specific drawing
or input capability. Its fixed entry policy adds `net.browse` and
`fs.write:/data`: the Reader uses `http.get` for HTTP/HTTPS GET to the dynamic
address-bar host and can save the loaded response after an explicit click. Raw
resolve/TCP/UDP and POST/PUT/PATCH/DELETE remain exact `net.connect` paths;
page links are same-origin, while an explicit address-bar URL or redirect may
cross origin. The Reader follows at most eight HTTP(S) redirects. TLS
roots/time/hostname validation and the existing body/content limits are
unchanged.

The shipped `/.system/examples/mica/editor.mica` demonstrates a bounded text
editor using a path `text_input`, document `list`, selected-line `text_input`,
buttons and a status `label`. It is launched with `gui.window`,
`fs.read:/data` and `fs.write:/data`; all three permissions remain subject to
manifest/launcher/entry-policy intersection. The editor accepts at most 32
lines and 32,512 bytes, normalizes CRLF/CR, and saves through atomic WriteFile
plus fsync without adding any GUI capability.

## Acceptance evidence

Run `make test-desktop` in the OrbStack workflow for repeated window creation,
slot reuse, clipboard, Pinyin and UTF-8 editing. `scripts/gui-qemu.sh` exercises
the full VNC-backed desktop, including real SSH and serial Mica clients. It
works on a copy of the disk image and records serial, QMP and screenshot
artifacts under `target/`.

The pixel checks decode PPM or PNG frames. They check terminal help, counter
edits, window geometry, focus restoration and the original client's unchanged
content after another client closes. Reader waits for both the expected
document rows and the HTTP status before the next click. Its local fixture must
receive two HTTP requests in total, with no request for the rejected link.
Editor must save atomically, fsync, reload and close cleanly. The Dock check
activates, restores, closes and relaunches Editor. The live clock and monitor
are excluded from application comparisons.

See [performance and recovery evidence](desktop-performance.md) for test
conditions and scope. QEMU TCG timings depend on host load.

## Deliberate limits

The retained toolkit supports four windows per application. There are no popup/modal menus,
tables/trees/tabs, drag-and-drop, predictive input, complex text shaping,
arbitrary-font selection, image decoding, per-client alpha, animation timelines,
3D/GPU acceleration or dynamic native modules. Filesystem native ELF execution
uses the `app` manager and currently has no native GUI toolkit binding.
