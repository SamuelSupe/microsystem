<h1 align="center"><img src="docs/assets/mark.svg" width="34" alt=""> MicroSystem</h1>

<p align="center">
  An experimental operating system in Rust, from a capability-based microkernel to a desktop and a handheld.
</p>

<p align="center">
  <a href="README.zh-CN.md">简体中文</a> &nbsp;·&nbsp;
  <a href="https://samuelsupe.github.io/microsystem/?lang=en">Website</a> &nbsp;·&nbsp;
  <a href="#quick-start">Quick start</a> &nbsp;·&nbsp;
  <a href="docs/architecture.md">Architecture</a> &nbsp;·&nbsp;
  <a href="docs/runbook.md">Runbook</a>
</p>

<p align="center">
  <a href="docs/gui.md"><img src="docs/assets/microsystem-vnc.png" width="73%" alt="MicroSystem desktop with a terminal, file browser and live monitor"></a>
  <a href="docs/mobile-0.4.md"><img src="docs/assets/mobile-0.4/edit-1-home.png" width="24.6%" alt="Mobile 0.4 home screen on the AArch64 QEMU device"></a>
</p>

<p align="center"><sub>Captured in QEMU &nbsp;·&nbsp; Desktop 1024 × 768 &nbsp;·&nbsp; Mobile 720 × 1600</sub></p>

MicroSystem boots on **AArch64, RV64GC and x86_64** with two virtual CPUs and 256 MiB of RAM. You can follow a note from a tap on the keyboard through a Mica application, a filesystem transaction and a cold reboot. The same kernel mechanisms support a serial shell, a windowed desktop and an AArch64 touch interface.

## Quick start

Use [OrbStack](https://orbstack.dev/) with Docker and Make. Run `docker context show` and check that it prints `orbstack`. From the repository root, pick one command. Make builds the development image with Rust 1.97.1 on first use.

| Start | Command | Connect |
| --- | --- | --- |
| Desktop | `make gui` | VNC at `127.0.0.1:5900` |
| Mobile 0.4 | `make run-mobile` | VNC at `127.0.0.1:5901` |
| Serial shell | `make run` | Use the current terminal |

Type `shutdown` at the serial prompt to power off. AArch64 is the default. Try `make ARCH=riscv64 gui` or `make ARCH=x86_64 run` for another desktop or serial target. Mobile has its own disk per scale. Back up `target/mobile/2/build/microsystem.img` before cleaning build output.

**On the desktop**, click a script in Files to preview it. Press **Ctrl+Space** for Pinyin input. In the serial shell, try `sysinfo`, `service list` or `mica -e 'print(40 + 2)'`. The [command guide](docs/commands.md) covers files, SQL, HTTP, service recovery and native apps.

## Mobile 0.4

Edit a note, then swipe up from the bottom to return home. Once the draft is saved, open **设置 → 电源** (Settings → Power). Freeze the background app and reclaim its process. Open Notes again to recover the draft and caret.

<p align="center">
  <img src="docs/assets/mobile-0.4/edit-1-keyboard.png" width="23.5%" alt="Editing a note with the Pinyin keyboard">
  <img src="docs/assets/mobile-0.4/managed-catalog.png" width="23.5%" alt="Signed apps in the managed catalog">
  <img src="docs/assets/mobile-0.4/resource-frozen.png" width="23.5%" alt="Frozen app with page and scheduling counters">
  <img src="docs/assets/mobile-0.4/energy-progress.png" width="23.5%" alt="Progress of a simulated transfer with a 15-second lease">
</p>

| Explore | What to try |
| --- | --- |
| [Notes and files](docs/mobile-0.2.md) | Rotate the device, enlarge text and recover an interrupted draft. |
| [Managed Mica apps](docs/mobile-0.3.md) | Install Capture or Review, grant access to one note and roll back the app with its private data. |
| [Process lifecycle](docs/mobile-freeze.md) | Inspect dispatch counts, freeze a client and recover its memory under pressure. |
| [Power and jobs](docs/mobile-jobs.md) | Disconnect the simulated link, retry a transfer and wake to the lock screen. |
| [System updates](docs/mobile-update.md) | Interrupt a trial boot and verify which kernel and data snapshot the A/B model selects. |

Mobile uses simulated power and transport. A Linux harness selects the QEMU boot slot. Physical suspend, wireless push and hardware boot recovery remain unverified. The swipe lock prevents accidental input. The serial console retains admin access. Use test data.

[Mobile guide and measurements](docs/mobile-0.4.md) · [App SDK](docs/mobile-sdk.md) · [Package format](docs/msapp.md) · [Roadmap](docs/mobile-plan.zh-CN.md) · [Reference board](docs/mobile-board.md)

## Inside the system

The kernel handles memory, scheduling, IPC, capabilities and device isolation. User-space services decide which files, devices and operations an application may use. The desktop and serial shell share MFS1 volumes. The mobile build selects a smaller service set.

<details>
<summary><strong>View the architecture diagram</strong></summary>

![Hardware, microkernel, services and application boundaries](docs/assets/microsystem-architecture.svg)

</details>

| Component | Implementation | Guide |
| --- | --- | --- |
| Boot and isolation | AArch64 EL1, OpenSBI and Sv39 on RV64GC, Multiboot2 on x86_64 Q35 | [Architecture](docs/architecture.md) · [Kernel](crates/kernel/) |
| IPC and services | Capability transfer, asynchronous replies, service supervision and ordered recovery | [ABI](docs/abi.md) · [Services](services/) |
| Storage and SQL | MFS1 transactions, mirrored metadata, offline checks and a 4,096-row SQL store with atomic snapshots | [MFS1](docs/mfs1.md) · [SQL](crates/sql/) |
| Accounts and network | User roles, key-based SSH, brokered HTTP and HTTPS | [Identity](docs/identity.md) · [SSH](docs/ssh.md) · [Network](docs/network.md) |
| Graphics and input | VirtIO-GPU, partial redraws, clipboard, Pinyin and touch navigation | [Desktop](docs/gui.md) · [Window service](services/windowd/) |
| Mica | Compiler, VM, permissions and GUI applications | [Programming guide](docs/mica-programming.md) · [Runtime](docs/mica.md) |

## Verification

`make test` runs the locked Rust workspace tests and the selected architecture’s QEMU checks. Use `make test-recovery` for service restarts or `make test-flush` for storage faults. The [runbook](docs/runbook.md) lists individual tests and troubleshooting steps.

| Mobile check | Command | Recorded result |
| --- | --- | --- |
| Full matrix | `make test-mobile` or `make MOBILE_SCALE=1 test-mobile` | Both scales passed. Each ran 71 boots, 119 document readbacks and 87 filesystem checks. |
| Freeze and reclaim | `make test-mobile-resources` | No new dispatches, CPU ticks or wakeups during a 60-second freeze. |
| Power and updates | `make test-mobile-power` and `make test-mobile-update` | Virtual resume and rollback passed. A separate 0.3 → 0.4 run used distinct kernels. |
| Timing | `make test-mobile-perf` | Under high load, cold and warm P95 exceeded their budgets. A separate run hit an app registration timeout. |
| 24-hour endurance | `make test-mobile-soak` | **Stopped after 7 of 288 cycles.** The disk checked clean after shutdown. Full-day stability remains unverified. |

[Mobile results](docs/assets/mobile-0.4/results.json) · [Desktop measurements](docs/desktop-performance.md) · [System comparison](docs/system-performance.md) · [Sync latency](docs/sync-latency.md)

## About

MicroSystem is an AI-assisted research project. Its supported targets are the documented QEMU machines. Reproducible experiments and contributions are welcome.

[MIT License](LICENSE) · [Third-party asset notices](assets/)
