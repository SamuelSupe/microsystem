# MicroSystem

![Targets](https://img.shields.io/badge/targets-AArch64%20%7C%20RV64GC%20%7C%20x86_64%20%2B%20QEMU-2563eb)
![Rust](https://img.shields.io/badge/implementation-Rust%202024-f97316)
![Status](https://img.shields.io/badge/status-research%20prototype-7c3aed)

> 一次由 AI 辅助、从多架构微内核延伸到存储、网络、SSH、GUI、用户态数据库与能力感知脚本运行时的完整操作系统生态实现尝试。

[官网](https://samuelsupe.github.io/microsystem/) · **简体中文** · [English](README.md)

MicroSystem 是一个小型、明确、端到端的操作系统实验。它并不是把 Linux 缩小重写，而是尝试回答一个更具体的问题：AI 能否帮助我们把一致的系统设计，从启动代码与硬件隔离一路推进到用户可操作的应用生态。

## 当前目标与实现状态

MicroSystem 支持三种 QEMU 启动配置，均使用两个虚拟 CPU 和 256 MiB 内存。
默认架构为 AArch64。RV64GC 在 `virt` 上使用 OpenSBI 和 Sv39，x86_64 在 Q35
上使用 GRUB Multiboot2 镜像。设备、中断和内存管理细节见[架构文档](docs/architecture.md)。

图形桌面和串口 Shell 共用系统服务与 MFS1 卷。窗口只提交发生变化的区域，
空闲服务可以休眠，存储服务重启后按依赖顺序恢复。对照方法、失败轮次和
各架构的实测范围见[性能与稳定性验证](docs/desktop-performance.md)。

系统还包括常驻 EL0 `db` 服务和 `microsystem-sql` 库：通过串口 shell
的 `sql` 命令提供有界 CRUD SQL 子集，使用 capability 约束的 protocol 10
IPC 端点，并通过 MFS1 以 CRC32C 校验和原子替换持久化 MSQLDB1 snapshot。
这是 MicroSystem 自有存储格式，不是 SQLite 兼容实现。

## 运行画面

桌面启动时会打开终端、文件浏览器和系统监视器。点击脚本即可预览，按 **F5** 刷新目录，
按 **Ctrl+Space** 切换拼音输入。顶部窗口栏用于切换和恢复窗口，底部 Dock 可以打开
终端、文件、监视器、阅读器和编辑器。

![MicroSystem 在 AArch64 QEMU 中运行的桌面](docs/assets/microsystem-vnc.png)

这张 1024×768 截图由 QMP 从启用 VNC 的虚拟机直接采集。山湖壁纸、窗口、图标、文字和
实时图表均由系统绘制。操作方式和验证步骤见[桌面指南](docs/gui.md)。

## 系统架构

设计将必须接触硬件的机制保留在 AArch64 EL1、RISC-V S-mode 或 x86_64
long mode，并把设备
策略放到相互隔离的 EL0/U-mode 服务中。应用通过 broker IPC 与 capability
使用资源，不直接获得原始 framebuffer、块设备、网络、DMA 或 IRQ 权限。

![MicroSystem 系统架构图](docs/assets/microsystem-architecture.svg)

主路径如下：

```text
QEMU virt / Q35 硬件 profile
          ↓
EL1 / S-mode / long mode 微内核：MMU · 调度 · IPC · capability · IRQ/IOMMU
          ↓
EL0 服务：init · devmgr · block · MFS1 · db · netd · sshd · windowd
          ↓
Mica 脚本与 GUI 应用：Counter · Reader · Editor · Terminal
```

## 已实现的部分

| 层次 | 当前实验内容 |
| --- | --- |
| 内核 | AArch64 EL1、RV64GC S-mode 与 x86_64 long mode 启动；MMU/Sv39、GICv3、PLIC/SBI 或 local APIC/IOAPIC 定时器/中断；调度、ASID、带 W^X 校验的 ELF 加载、capability 派生/撤销与有界资源回收 |
| 隔离 | 基于 DTB 或 PCI config 的 VirtIO 发现、SMMUv3、RISC-V IOMMU 或 Intel VT-d 域设置、设备授予，以及严格的特权机制 / 用户策略边界 |
| 存储 | MFS1 事务文件系统、元数据镜像、fsck、受限离线修复，以及断电和确定性故障注入路径 |
| 数据库 | 常驻 EL0 `db` 服务、有界 `microsystem-sql` CRUD 子集、4 KiB IPC 响应、全局 4,096 行预算、MSQLDB1 snapshot、CRC32C 校验、MFS1 原子持久化，以及损坏时 fail-closed |
| 网络与访问 | EL0 `netd`、端点 broker 网络、有限 HTTP/HTTPS 访问、SSH 会话，以及脚本权限交集策略 |
| 桌面 | VirtIO-GPU/输入设备 profile、代码绘制的 1024×768 桌面、保留式 GUI 命令流、窗口管理、输入批处理、damage culling，以及 Terminal、Files、Monitor、Reader、Editor |
| 运行时 | Mica 词法器/编译器/VM、能力感知权限、文件系统/网络/GUI broker，以及有界应用槽位 |

当前仓库面向 QEMU `virt-7.2` AArch64、RV64GC QEMU `virt` 与 x86_64 Q35
profile。它是
研究型原型，不是 Linux/POSIX 发行版、通用桌面系统，也不承诺任意真实硬件
或 ELF 兼容性。

## 快速开始

推荐使用固定 Rust toolchain 与 OrbStack Docker context：

```sh
docker context show                         # 预期：orbstack
make build
make test
make fsck
ARCH=x86_64 make build
ARCH=x86_64 make run                 # x86_64 Q35 串口路径
```

同一组命令可通过 `ARCH=riscv64` 或 `ARCH=x86_64` 选择架构。例如，
`make ARCH=riscv64 gui` 可以启动 RV64GC 桌面。下面给出 RISC-V 的底层命令示例。

```sh
ARCH=riscv64 cargo build --release \
  --target riscv64gc-unknown-none-elf \
  -p microsystem-kernel --features baremetal
ARCH=riscv64 qemu-system-riscv64 \
  -machine virt,iommu-sys=on -bios default -cpu rv64 \
  -kernel target/riscv64gc-unknown-none-elf/release/microsystem-kernel \
  -nographic
```

该 RISC-V 命令使用 QEMU 的默认 OpenSBI 固件：OpenSBI 运行在 M-mode，并把
带 DTB 的 S-mode 入口交给内核；仓库不内置 OpenSBI 镜像。profile 证据与完整
矩阵状态见[系统架构](docs/architecture.md)和[运行手册](docs/runbook.md)。

运行串口 shell：

```sh
make run
```

shell 文件系统命令支持绝对路径和相对于 `cd` 工作目录的路径，同时支持简写和显式 `fs` 命名空间：
`ls/list`、`cat/read`、`stat`、`touch/create`、`cp`、`write`、`append`、`mkdir`、
`rmdir`、`mv/rename`、`rm/remove/unlink`、`fsync` 和 `sync`。文件传输受
4 KiB 文件系统共享帧限制。

文件命令的完整参数可用单引号或双引号包围：`write "work notes" "hello"`、
`append "work notes" " world"`、`grep "hello world" "work notes"`。
引号不执行转义、变量展开或参数拼接。`append` 会创建不存在的文件，并在一次
文件系统服务请求内追加内容；持久化仍需 `fsync` 或 `sync`。
`mv 文件 目录` 会移动到该目录下，并拒绝覆盖已存在的目标。

串口 shell 的完整命令面还包括 `help`、`pwd`、`cd`、`echo`、`clear`、
`history`、`ps`、`kill`、`wait`、`uptime`、`sleep`、`date`、`free`、
`sysinfo`，以及 `head`、`tail`、`wc`、`hexdump/xxd`、`grep`、`find`、
`tree`、`du`、`df`；网络命令为 `curl`、`nslookup`、`netstat`、`net`，程序命令为
`run`、`mica`，系统命令为 `exit`、`shutdown`、`poweroff`、`reboot`。
`fs <command>` 暴露相同的文件系统命名空间和别名；支持有界选项
`head/tail -n N`、`mkdir -p`、`cp -r`、`rm -r`。

串口 shell 还提供有界 SQL 服务：

```text
sql CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)
sql INSERT INTO users VALUES (1, 'Alice')
sql SELECT * FROM users WHERE id = 1
```

支持的子集包括 `CREATE`、`DROP`、`INSERT`、`SELECT`、`UPDATE`、`DELETE`，以及
`INTEGER`、`TEXT`、`BOOL`、`NULL`、primary key 和 `NOT NULL` 语义。每条语句
上限为 4 KiB；数据库全局最多 4,096 行；写入语句以一个有界 MFS1 snapshot
事务提交到 `/.system/db/main.db`。snapshot 损坏或不可用时，服务仍保持
`Ping` 在线，但会禁用 SQL 执行，不会静默替换数据库。完整 wire contract 与存储边界见
[`docs/abi.md`](docs/abi.md) 和 [`docs/architecture.md`](docs/architecture.md)；
该服务不兼容 SQLite。

串口 shell 还提供一个有界的 curl 风格 HTTP 客户端，支持 HTTP/HTTPS
GET、`-i`/`--include`、`-s`/`--silent`，以及写入绝对 MFS 路径的原子
`-o`/`--output`：

```text
curl -i https://example.com/
curl -s -o /data/response https://example.com/
```

它只通过 `net.browse` broker 执行 GET：HTTP 是明文路径，HTTPS 使用带证书、
主机名和时间校验的受信任 TLS 路径。响应上限为 32 KiB；串口输出要求正文
是 UTF-8，`-o` 会把响应原子写入绝对 MFS 路径并 fsync。原始 TCP/UDP、
POST/PUT/PATCH/DELETE 以及低层 TLS broker 不属于该命令边界。

GUI Terminal 与串口 shell 共享文件系统 parser、别名、引号参数、工作目录路径
解析和 MFS broker 行为。GUI Terminal 还提供真实应用进程列表 `ps`、`kill/wait`、
系统与时间信息、历史记录、`netstat` 和电源控制；DNS、curl、SQL 和 Mica
执行通过串口 shell 使用。

两个终端均支持 `service list`、`service status NAME`、`service stop NAME` 和
`service restart NAME`。init 按依赖顺序恢复服务，并限制重试次数。GUI Terminal
的 `sleep`/`wait` 异步执行，可用 Ctrl+C 中断，期间仍能操作桌面。原生进程
容量为 16；堆与匿名区域按需分配，分配器支持超出初始堆的分配及回收。
`make test-perf` 在独立磁盘副本上测量桌面启动、空闲 IPC、八次写入与同步，
并在存储服务重启后核对数据。测试条件和结果见[性能与稳定性验证](docs/desktop-performance.md)。
运行 `MICROSYSTEM_BENCH_SSH=1 make test-perf` 可同时测量已登录 SSH 会话的空闲开销和命令响应时间，
详见[系统对照报告](docs/system-performance.md)。

`make test-recovery` 使用独立磁盘副本验证服务恢复与命令中断。
`make test-flush` 延迟两次刷盘，再挂起下一次刷盘，检查提交时机、故障恢复、内容读回和离线一致性。
`make test-soak` 循环验证原子写入、原生程序执行和网络恢复，默认运行 12 轮，
可用 `MICROSYSTEM_SOAK_ROUNDS=240 make test-soak` 延长测试。
整体功能完善进度见[工作清单](.workflow/os-maturity/plan.md)。

账户、角色、文件/进程所属用户、公钥管理、SSH 主机密钥轮换与本地审计见
[账户契约](docs/identity.md)。使用 `user list`、`whoami`、
`user add alice operator`、`user key-add alice HEX`、`user switch alice` 和
`user audit`；`make test-identity` 使用独立磁盘验证。串口是受信任的 root
管理入口，远程登录只支持 Ed25519 公钥。退出桌面切换到只读 guest。

从磁盘安装和运行静态 ELF：

```text
app install example v1 /.system/examples/native/counter.elf 64 stats
app run example
app update example v2 /.system/examples/native/counter.elf 64 all
app rollback example
app info example
```

每个版本保存 ELF 校验和及能力授权，启动前重新校验；更新不影响已运行
进程的镜像。`64` 表示初始 1 MiB 堆之外最多 64 页匿名内存，`stats` 授予
系统计数器读取权限，`all` 授予计数器及随机数读取权限。`app exec /绝对路径`
可运行未安装的静态 ELF，使用默认内存预算及空的信息能力授权。

Mica GUI 应用支持四个独立窗口、共享 UTF-8 剪贴板和基础拼音输入
（Ctrl+Space）。Ctrl+A 后 Ctrl+C/X/V 操作输入框选区；Terminal 用
Ctrl+Shift+C/V 复制和粘贴当前输入行。`make test-desktop` 验证重复窗口
生命周期、剪贴板及中文编辑。边界和可编辑词典见 [桌面文档](docs/gui.md)。

运行 GUI profile。QEMU 命令会打印 VNC/QMP 端点；默认 VNC 端口是 `5900`。

```sh
make gui
```

Mica 示例：

```text
mica -e 'print(40 + 2)'
mica --gui --timeout 86400s --allow gui.window /mica/gui-counter.mica
mica --gui --timeout 86400s --allow gui.window --allow net.browse \
  --allow fs.write:/data \
  /.system/examples/mica/browser.mica -- https://example.com/
```

Reader 最多跟随 8 次 HTTP(S) 重定向；点击 Save 可将不超过 32,512 字节的原始
响应原子保存到 `/data`。网页中的链接仍限制为同源。

## 已记录的验收证据

[验证报告](docs/desktop-performance.md)记录了启动、写入同步、服务恢复和桌面操作的实测结果。
`make test` 先执行整个 Rust 工作区的锁定依赖测试，再运行所选架构的 QEMU 脚本。
各项验证的命令、日志位置和故障排查步骤见[运行手册](docs/runbook.md)。
[历史记录](.workflow/microsystem-kernel/results/tests.md)对应较早版本。

## 仓库结构

```text
crates/kernel/     EL1、S-mode 与 x86_64 启动/运行机制
crates/mfs1/       MFS1 文件系统实现
crates/sql/        有界 SQL parser、executor 与 MSQLDB1 snapshot 格式
crates/mica/       Mica 语言、VM、权限与标准库
crates/gui/        GUI ABI 与命令流类型
services/          静态 EL0 服务与示例应用，包括 `db`
assets/            guest 镜像使用的 CA 与字体输入
docs/              架构、ABI、GUI、MFS1、网络、SSH 与 runbook 文档
scripts/           OrbStack/QEMU 构建和验收辅助脚本
xtask/             镜像生成与 QEMU 编排
```

## 推荐阅读

- [系统架构](docs/architecture.md) — 启动、地址空间、IPC、capability、存储与 GUI 边界。
- [ABI](docs/abi.md) — protocol 10、数据库 frame、响应布局与服务契约。
- [GUI profile](docs/gui.md) — windowd、保留式 Present、输入、启动策略与 VNC/QEMU 路径。
- [Mica 编程说明（中文）](docs/mica-programming.zh-CN.md) — 从第一个脚本到权限、文件、HTTP 和 GUI 示例。
- [Mica Programming Guide](docs/mica-programming.md) — English guide for language basics and broker APIs.
- [Mica runtime contract](docs/mica.md) — 语言、VM 限制、权限与 broker API。
- [MFS1](docs/mfs1.md) — 事务格式、恢复、故障模型、fsck 与修复边界。
- [网络与 `netd`](docs/network.md) — 端点策略与有界网络能力。
- [SSH](docs/ssh.md) — SSH 命令与启动策略。
- [Runbook](docs/runbook.md) — 可复现命令与已有验收证据。

## 项目意图

MicroSystem 刻意保持足够小，便于阅读；同时保持足够完整，能够暴露真实取舍。核心问题很实际：AI 辅助的工程循环，能否交付的不只是零散内核代码，而是一套在存储、网络、GUI、应用、故障处理和安全边界上保持一致的操作系统生态？

答案仍在探索中。欢迎贡献代码、提出批评，并复现实验。

## 许可证

MicroSystem 采用 [MIT 开源许可证](LICENSE)。第三方素材仍遵循各自的许可
条款，详见 [`assets/`](assets/) 中的说明，包括随仓库提供的字体和证书材料。
