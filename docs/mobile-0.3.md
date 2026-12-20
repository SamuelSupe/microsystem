# MicroSystem Mobile 0.3 使用与验证记录

**0.3 交付了可在 AArch64 QEMU 上运行的受控应用平台。** 两款独立的 Mica 应用「摘录」和「校阅」共用系统选择器，在同一用户下各自保存数据。安装、写回和回滚都由用户在系统界面确认。本轮对应[移动计划的 V11](mobile-plan.zh-CN.md#verification)。

<p>
  <img src="assets/mobile-0.3/managed-catalog.png" width="218" alt="企业应用中的摘录和校阅">
  <img src="assets/mobile-0.3/managed-consent.png" width="218" alt="授予摘录单次或前台读取权限">
  <img src="assets/mobile-0.3/update-update.png" width="218" alt="更新时显示新增写入权限">
</p>

[实测结果与镜像摘要](assets/mobile-0.3/results.json) · [签名、验包和离线分发](msapp.md) · [Mica SDK 1](mobile-sdk.md) · [消息 ABI](abi.md#mobile-profile) · [0.2 交互手册](mobile-0.2.md)

## 1. 运行与操作

在仓库根目录使用本地 OrbStack Ubuntu 启动已打包的 2× 设备。需要 Bash、QEMU AArch64、flock 和 sha256sum。

```sh
orb -m ubuntu bash -lc 'bash target/mobile/0.3/device/run.sh'
```

连接 `vnc://127.0.0.1:5901`，用鼠标模拟单指触控。串口输入 `shutdown` 并等待退出。压缩包 `target/mobile/0.3/microsystem-mobile-0.3-aarch64.tar.gz` 解压到空目录后也可在 OrbStack 内运行 `bash device/run.sh`。首次启动校验内核和出厂镜像，再创建独立的 `data.img`，以后沿用。清理 `target/` 前先备份数据盘。

1. 解锁后新建便签，键入 `nihao`，选择「你好」并保存。底边上滑返回主屏。
2. 进入「企业应用」→「摘录」→「查看安装包」。核对应用 ID、版本、签名和读取范围后安装。v1 试运行成功才会显示「版本与数据已确认」。
3. 选择一篇便签。拒绝后应用拿不到正文。选择「仅读取一次」后点「读入便签」，结果写入摘录的私有空间。选择「前台读取」可以重复读取同一篇，最长五分钟，可主动撤销。离开应用或锁屏后需重新选择。撤销不会抹掉已导入的内容。
4. 返回详情检查更新。v2 增加写入申请，取消更新仍可使用 v1。更新后重新选择便签，点「仅写入一次」和「预览写回内容」。确认后替换整篇正文，修订号递增。需先处理同篇草稿。文档已被他人修改时须重新选择。
5. 在详情中回滚，恢复 v1 和更新前的私有记录。已写入的用户便签保持更新后的正文。卸载删除该应用的安装与回滚快照，再安装从空记录开始。另一个应用的数据不受影响。

<p>
  <img src="assets/mobile-0.3/update-write.png" width="218" alt="确认以摘录替换选定便签正文">
  <img src="assets/mobile-0.3/update-rollback.png" width="218" alt="回滚前说明私有记录与便签的处理方式">
  <img src="assets/mobile-0.3/managed-review-import.png" width="218" alt="校阅单独统计字符并保存预览">
</p>

## 2. 从源码运行与迁移

本轮使用本地 OrbStack Ubuntu、Rust 1.97.1、`aarch64-unknown-none-softfloat`、QEMU 10.1.0 和 TCG。测试需要 Python 3.11 以上及带 Python 插件的 nbdkit。每一档都有独立工作目录和排他锁。同一档运行中的设备须先正常关机。

```sh
orb -m ubuntu bash -lc 'scripts/mobile.sh build'
orb -m ubuntu bash -lc 'scripts/mobile.sh run'
orb -m ubuntu bash -lc 'scripts/mobile.sh test'
orb -m ubuntu bash -lc 'MICROSYSTEM_MOBILE=1 scripts/mobile.sh test --platform-only'
orb -m ubuntu bash -lc 'MICROSYSTEM_MOBILE=1 scripts/mobile.sh test --interaction-only'
orb -m ubuntu bash -lc 'MICROSYSTEM_MOBILE=1 scripts/mobile.sh test --quick'
orb -m ubuntu bash -lc 'scripts/mobile.sh test --perf'
```

完整移动测试覆盖便签、输入、持久化、服务恢复、V10 和 V11。三架构 V09 与性能采样独立运行。`--platform-only` 仅执行 V11，`--interaction-only` 仅执行 V10，`--quick` 抽测早期基础流程，跳过 V10 和 V11。运行证据在 `target/mobile/<档位>/target/mobile/<内核摘要前12位>/<运行编号>/`。本轮使用 Linux 机器直接执行。OrbStack Docker 的 `make build-mobile`、`make run-mobile`、`make test-mobile`、`make test-mobile-platform`、`make test-mobile-interaction` 和 `make test-mobile-perf` 仅用 `make -n` 核对展开命令。

### 从 0.2 数据盘升级

请先关机。旧盘需要写入四个签名候选包，独立包的启动脚本不会自动修改旧盘。下面只操作 0.2 独立包生成的 `data.img` 的副本。若是源码版，请将源路径换成原交互盘 `target/mobile/2/build/microsystem.img`。

```sh
orb -m ubuntu bash -lc '
  set -eu
  work=$(mktemp -d)
  echo "$work"
  cp target/mobile/0.2/device/data.img "$work/upgrade.img"
  cp -a .cargo Cargo.toml Cargo.lock rust-toolchain.toml assets crates services scripts xtask "$work/"
  cd "$work"
  export ARCH=aarch64 MICROSYSTEM_MOBILE=2 MICROSYSTEM_DISK_PATH="$work/upgrade.img"
  cargo run --locked -p xtask -- build
  target/debug/xtask gui
'
```

关机后保存上述目录中的 `upgrade.img`。如需使用独立包继续运行，只在新解压且没有 `data.img` 的目录中把它复制为 `device/data.img`。保留原盘用于退回 0.2。

## 3. 实现与限制

| 层次 | 本轮契约 |
|---|---|
| [签名包](../crates/msapp/src/lib.rs)与[离线工具](../xtask/src/msapp.rs) | `MSAPP01` 格式，Ed25519 验签，SHA-256 入口摘要。设备信任构建时登记的发行者，仅开放两个应用 ID、v1/v2 和 SDK 1。开发包随盘分发，签名私钥不进仓库或镜像。离线导入只替换候选包 |
| [安装事务](../services/fs/src/mobile/apps/state.rs) | 检查与同意后再次验包。试启动和迁移在暂存状态中进行，确认成功才原子发布包含程序、私有数据与上一版快照的记录。每个应用保留一级回滚。失败时先重新查询已发布状态 |
| [文件服务](../services/fs/src/mobile/apps.rs) | 私有目录按用户、发行者公钥和应用 ID 分开，目录 0700、记录 0600。会话绑定身份代次、端点令牌和内核提供的进程号。一次性句柄在 I/O 前消耗。写回检查原修订，不能用旧授权重试。前台读取上限为 300 秒 |
| [系统界面](../services/windowd/src/mobile/managed.rs)与[运行时](../services/windowd/src/mobile/app_session.rs) | 同一时间一个前台受管应用。系统掌握文档 ID、授权和写入确认。应用只收到已授权的文本。每个版本的私有记录、导入正文和写回正文各限 4,096 个 UTF-8 字节，预览上限 512 字节。内置便签仍可编辑更长正文，超限文档不能直接导入受管应用 |

仅支持启用的普通操作员 `micro`，UID 1000。滑动锁屏只防误触，串口仍有管理权限。请使用测试数据。当前范围不含任意第三方应用商店、持久后台授权、通用网络权限、整机 A/B 更新、设备认证、存储加密或物理设备测试。

## 4. 验收结果

实测日期为 2026-12-20。下表使用正常构建的设备和真实 MFS1 文件系统。自动化通过 QMP 发送触控和按键，读取串口、磁盘正文与扫描输出。[V11 脚本](../scripts/mobile_platform.py)与[移动验收驱动](../scripts/mobile-qemu.py)可单独复跑。

| 验收项 | 结果 |
|---|---|
| V11 应用与权限 | 2× 全量及 1× 专项各通过 11 次平台启动。两应用分别安装、读取、升级、写回、回滚和卸载。覆盖拒绝、单次访问、前台连续读取、主动撤销、锁屏、取消提权、重启及重装。摘录写回 001 为「摘录 · 现场记录」，校阅写回 002 为「已复核 · 2 字 · 你好」。卸载后两篇正文均保持修订 2 |
| V11 失败路径 | 篡改包无法通过检查，已签名但试启动失败的包也未发布。两者均能重新运行旧程序并读到原私有记录。私有写入注入 ENOSPC 后重新打开，仍得到上次已确认的记录 |
| V11 升级中断 | 取应用快照最终原子替换的四个真实块写入检查点，逐盘独立启动、运行应用、检查版本、权限、数据格式、预览和用户文档，启动前后均做 fsck。两档各 4/4 通过，详见下表 |
| 应用与文件服务测试 | 默认、1×、2× 三种配置各 106 项通过，无失败或忽略。含跨应用与旧句柄拒绝、PID 复用、账户换代、300 秒到期边界、修订冲突、替换待确认包、窗口服务重建、四次刷盘故障及幂等重试。到期边界使用可控时钟。另用独立测试发行者验证签名、验签、策略拒绝和离线导入，临时签名种子已删除 |
| 移动基础回归与 V10 | 2× 全量共 56 次启动、98 次正文核对、47 次离线检查。10 轮触屏编辑后重启读回均一致。windowd、mfs、block 各 3 次重启。预热 10 轮后开关任务 100 轮，前后均有 41,157 个空闲页。1× 快速回归与独立 V10 均通过。覆盖旋转、焦点、大字、通知、草稿冲突和故障恢复 |
| V09 桌面 | AArch64、RISC-V 64 和 x86_64 的构建、串口、桌面复测通过，六张盘均 clean。AArch64 另通过身份、服务恢复和刷盘异常，三张盘均 clean。身份测试包含 36 次 SSH 重连，仅针对桌面 |
| 0.2 数据盘迁移 | 基于原验收盘的两份独立副本分别验证重新构建的内核和交付内核。保留修订 2、150% 字号、30 字节草稿及位于字节 27 的光标。摘录导入后跨重启恢复，再在「你」「好」之间插入 x 并保存，重启逐字读回修订 3，各 6 次 fsck clean。原盘摘要未变 |
| Chrome 实测 | 将交付包解压到空目录，按包内脚本启动，通过本地 noVNC 操作。触屏键入「你好」，安装摘录、授权读入、确认升级、预览并写回、回滚到 v1。私有记录恢复为「你好」。关机重启后从 MFS1 读到修订 2「摘录 · 你好」。控制台未见警告或错误，离线检查 clean |

| 中断时刻 | 启动版本 | 私有格式 | 读取所选文档 | 申请写入 |
|---|---|---|---|---|
| 记录已写入 `records` | v1 | 1 | 可申请 | 不允许 |
| 数据已刷盘 `data-flushed` | v1 | 1 | 可申请 | 不允许 |
| 超级块已写入 `superblock` | v2 | 2 | 可申请 | 可申请 |
| 最终刷盘完成 `published` | v2 | 2 | 可申请 | 可申请 |

中断试验使用 nbdkit 对已完成的块请求取快照，覆盖明确的写入顺序。没有模拟扇区撕裂、硬件控制器失序或整机断电。检查点针对应用升级，旧数据盘迁移仅验证正常路径。

### 首轮失败与复验

- 在一次保存故障注入中，满盘后的暂存数据尚待写回，随后注入全盘一次性刷盘错误时 MFS 退出。记录与后台写回先消耗下一枚故障标记相符，原日志不足以确认请求归属。脚本现在先显式同步，隔离两次注入。分别验证满盘与刷盘错误都保留修订 3，重试得到修订 4。另一次慢写超时后核对并重试仍为修订 5。未修改后台 I/O 错误的服务重启策略。
- 新增校阅写回用例初次将按编号倒序的第二行当成便签 002。修正选行后同时核对两篇正文，未改产品代码。
- 桌面首轮并行测试中，AArch64 和 x86_64 等待第二个客户端超时。同一批内核单独重跑成功，重新构建的三架构回归也成功。隔离实验在 0.2 与 0.3 都能复现桌面还原窗口时，延迟到达的大尺寸旧帧被拒后 Mica 客户端退出。首轮记录与此相符，尚无法确认唯一原因。此桌面时序问题保留，未放宽窗口边界检查。

## 5. 性能与证据

2× 交付内核，双核 Cortex-A72、256 MiB、QEMU TCG。启动 10 轮。便签计时在独立轮次交替执行新建会话和恢复同一会话各 30 次，均完成，无剔除样本。P95 取排序后第 `ceil(0.95 × n)` 项。

| 指标 | 样本 | 中位数 | P95 | 最大值 |
|---|---:|---:|---:|---:|
| QEMU 到首次解锁可交互 | 10 | 1.277 s | 1.3318 s | 1.3318 s |
| 便签冷启动 | 30 | 47.55 ms | 80.98 ms | 93.62 ms |
| 便签热切换 | 30 | 16.575 ms | 21.17 ms | 47.80 ms |

首帧和服务在线中位数分别为 1.1448 秒与 1.1526 秒。空闲 60.005 秒，按总内存减空闲页估算占用 95.23 MiB，起止空闲页相同。GPU 仅刷新一个时钟区域，共 82,544 像素，零次全屏刷新。QEMU 消耗 4.08 CPU 核秒，IPC 每秒 211.57 次，采样的 IRQ 计数未变。该计时包含模拟器和驱动开销，未测物理触控延迟、续航或温度。未据此推断相对上一版的性能变化。

本地原始证据在 `target/mobile/0.3/`。其中 `acceptance`、`scale1`、`interaction1`、`quick1` 和 `performance` 各有逐轮记录。`upgrade-device` 保存交付内核迁移过程，`v09` 保存桌面回归，`v09-analysis`、`diagnostics` 和 `first-pass` 保存首轮诊断与复验。可用下列命令核对源码和交付包。

```sh
orb -m ubuntu bash -lc '
  set -eu
  sha256sum -c target/mobile/0.3/source-sha256.txt
  cd target/mobile/0.3
  sha256sum -c SHA256SUMS
  cd device
  sha256sum -c SHA256SUMS
'
```
