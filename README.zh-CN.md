<h1 align="center"><img src="docs/assets/mark.svg" width="34" alt=""> MicroSystem</h1>

<p align="center">
  用 Rust 开发的实验性操作系统，涵盖基于能力的微内核、图形桌面与触屏手持设备。
</p>

<p align="center">
  <a href="README.md">English</a> &nbsp;·&nbsp;
  <a href="https://samuelsupe.github.io/microsystem/">官网</a> &nbsp;·&nbsp;
  <a href="#快速开始">快速开始</a> &nbsp;·&nbsp;
  <a href="docs/architecture.md">系统架构</a> &nbsp;·&nbsp;
  <a href="docs/runbook.md">运行手册</a>
</p>

<p align="center">
  <a href="docs/gui.md"><img src="docs/assets/microsystem-vnc.png" width="73%" alt="MicroSystem 桌面的终端、文件浏览器和实时监视器"></a>
  <a href="docs/mobile-0.4.md"><img src="docs/assets/mobile-0.4/edit-1-home.png" width="24.6%" alt="AArch64 虚拟手持设备上的 Mobile 0.4 主屏"></a>
</p>

<p align="center"><sub>QEMU 直接截帧 &nbsp;·&nbsp; 桌面 1024 × 768 &nbsp;·&nbsp; 手持设备 720 × 1600</sub></p>

MicroSystem 可以在 **AArch64、RV64GC 和 x86_64** 三种 QEMU 虚拟机上启动，均使用双核和 256 MiB 内存。输入一篇便签，就能沿着源码追踪触控事件如何送达 Mica 应用、文档如何写入 MFS1，以及系统重启后如何读回正文。串口、桌面和 AArch64 手持设备共用一套内核机制。

## 快速开始

准备好 [OrbStack](https://orbstack.dev/)、Docker 和 Make，执行 `docker context show`，确认输出为 `orbstack`。在仓库根目录任选下列命令启动。首次运行会构建包含 Rust 1.97.1 的开发镜像。

| 使用方式 | 启动命令 | 连接方式 |
| --- | --- | --- |
| 图形桌面 | `make gui` | VNC 连接 `127.0.0.1:5900` |
| Mobile 0.4 | `make run-mobile` | VNC 连接 `127.0.0.1:5901` |
| 串口 Shell | `make run` | 在当前终端操作 |

在串口输入 `shutdown` 正常关机。默认架构为 AArch64。试用其他架构时，可以运行 `make ARCH=riscv64 gui` 或 `make ARCH=x86_64 run`。移动版按显示档位分别保存磁盘。清理构建目录前，请先备份默认的 `target/mobile/2/build/microsystem.img`。

**初次使用桌面**，在文件浏览器中点击脚本即可预览。按 **Ctrl+Space** 切换拼音输入。在串口试试 `sysinfo`、`service list` 或 `mica -e 'print(40 + 2)'`。[命令手册](docs/commands.zh-CN.md)提供文件操作、SQL、HTTP、服务恢复与原生应用示例。

## Mobile 0.4

编辑一篇便签，从底部上滑回到主屏。草稿保存后，进入**设置 → 电源**，点击「冻结后台」，再点击「回收一项」。重新打开便签，文字和光标会回到离开时的位置。

<p align="center">
  <img src="docs/assets/mobile-0.4/edit-1-keyboard.png" width="23.5%" alt="软键盘与拼音候选词">
  <img src="docs/assets/mobile-0.4/managed-catalog.png" width="23.5%" alt="企业应用里的签名应用目录">
  <img src="docs/assets/mobile-0.4/resource-frozen.png" width="23.5%" alt="冻结后查看页数和调度次数">
  <img src="docs/assets/mobile-0.4/energy-progress.png" width="23.5%" alt="15 秒租期内的模拟同步进度">
</p>

| 功能 | 可以动手试什么 |
| --- | --- |
| [便签和文件](docs/mobile-0.2.md) | 旋转设备、放大字号，恢复一次被中断的编辑。 |
| [受管 Mica 应用](docs/mobile-0.3.md) | 安装摘录或校阅，只授权一篇文档，再把应用和私有数据一起回滚。 |
| [冻结与回收](docs/mobile-freeze.md) | 观察后台进程调度计数，冻结应用，在内存压力下回收进程。 |
| [电源与任务](docs/mobile-jobs.md) | 断开模拟网络，观察重试。休眠后唤醒，检查是否先显示锁屏。 |
| [系统更新](docs/mobile-update.md) | 在试启动时中断更新，核对 A/B 模型选中的内核和数据快照。 |

移动版模拟设备电源和传输链路，A/B 启动槽由 Linux 侧测试程序选择。尚未验证物理休眠、无线推送和硬件引导恢复。滑动锁屏仅防误触，串口保留管理员权限。请使用测试数据。

[0.4 操作与实测](docs/mobile-0.4.md) · [应用 SDK](docs/mobile-sdk.md) · [签名包格式](docs/msapp.md) · [移动计划](docs/mobile-plan.zh-CN.md) · [参考板选型](docs/mobile-board.md)

## 系统结构

微内核负责内存、调度、进程间通信、能力管理和设备隔离。用户态服务决定应用能访问哪些文件和设备、执行哪些操作。桌面和串口共享 MFS1 卷，移动版按需启动较少的常驻服务。

<details>
<summary><strong>展开系统架构图</strong></summary>

![硬件、微内核、用户态服务和应用之间的边界](docs/assets/microsystem-architecture.svg)

</details>

| 模块 | 实现 | 深入阅读 |
| --- | --- | --- |
| 启动与隔离 | AArch64 EL1、RV64GC 的 OpenSBI 与 Sv39、x86_64 Q35 的 Multiboot2 | [架构](docs/architecture.md) · [内核](crates/kernel/) |
| IPC 与服务 | 能力转移、异步回复、服务监督与按依赖顺序恢复 | [ABI](docs/abi.md) · [服务源码](services/) |
| 存储与 SQL | MFS1 事务、元数据镜像、离线检查，支持原子快照的 4,096 行 SQL 数据库 | [MFS1](docs/mfs1.md) · [SQL](crates/sql/) |
| 账户与网络 | 用户角色、公钥 SSH、由服务代理的 HTTP 和 HTTPS 请求 | [身份](docs/identity.md) · [SSH](docs/ssh.md) · [网络](docs/network.md) |
| 图形与输入 | VirtIO-GPU、局部重绘、剪贴板、拼音输入和触控导航 | [桌面](docs/gui.md) · [窗口服务](services/windowd/) |
| Mica | 编译器、虚拟机、权限与图形应用 | [中文编程指南](docs/mica-programming.zh-CN.md) · [运行时](docs/mica.md) |

## 验证结果

`make test` 运行锁定依赖的 Rust 工作区测试和所选架构的 QEMU 验收。用 `make test-recovery` 验证服务重启，用 `make test-flush` 验证刷盘故障。各项测试的命令和排错步骤见[运行手册](docs/runbook.md)。

| 移动版验证 | 命令 | 本轮结果 |
| --- | --- | --- |
| 完整行为矩阵 | `make test-mobile` 或 `make MOBILE_SCALE=1 test-mobile` | 两档均通过，每档 71 次启动、119 次正文读回、87 次文件系统检查。 |
| 冻结与回收 | `make test-mobile-resources` | 持续冻结 60 秒，派发、CPU tick、唤醒次数均零增长。 |
| 电源与更新 | `make test-mobile-power` 和 `make test-mobile-update` | 虚拟唤醒和回滚通过。另用不同内核完成 0.3 → 0.4 升级演练。 |
| 性能 | `make test-mobile-perf` | 高负载下冷启动和热切换 P95 均超出预算。另一次诊断出现应用注册超时。 |
| 24 小时稳定性 | `make test-mobile-soak` | **完成 7/288 轮后主动停止。** 关机后磁盘检查正常，整日稳定性尚未验证。 |

[移动版数据](docs/assets/mobile-0.4/results.json) · [桌面测量](docs/desktop-performance.md) · [系统对照](docs/system-performance.md) · [同步延迟](docs/sync-latency.md)

## 关于项目

MicroSystem 是一项由 AI 辅助开发的操作系统研究项目。目前以文档列出的 QEMU 机型为验证目标，欢迎提交可复现的实验、问题和改进。

[MIT 许可证](LICENSE) · [第三方素材许可](assets/)
