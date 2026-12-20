# Mobile 0.4 系统更新与断电验证

[移动计划 V13](mobile-plan.zh-CN.md#verification) 的系统更新部分使用 [A/B 引导模型](../scripts/mobile_update.py)。在本地 OrbStack Ubuntu 中，选择器决定 QEMU 实际启动哪一个 AArch64 内核、挂载哪一份 MFS1 数据。每次选择都从磁盘重新读控制记录。用户改动和错误注入都只发生在临时副本。

## 复跑

在仓库根目录运行以下命令即可用同一内核验证两个槽，适合新克隆的仓库。

```sh
orb -m ubuntu bash -lc 'scripts/mobile.sh test --update-only'
```

要复现跨版本演练，先准备独立的 0.3 设备目录。示例中的 `target/mobile/0.3/device` 为本地归档，不随 Git 分发。旧版本目录需包含同一显示档位的 `microsystem-kernel`、`microsystem.img` 和 `SHA256SUMS`，且为尚未写入用户便签的出厂盘。

```sh
orb -m ubuntu bash -lc '
  export MICROSYSTEM_PREVIOUS_DEVICE="$PWD/target/mobile/0.3/device"
  MICROSYSTEM_MOBILE=2 scripts/mobile.sh test --update-only
'
```

未提供 `MICROSYSTEM_PREVIOUS_DEVICE` 时，使用本次构建的同一份内核和种子盘演练两槽，启动控制中使用不同的模拟版本号。此时 `update_start.different_kernels` 为假，不能据此声明跨版本迁移通过。

若已有构建产物，可用以下方式直接复测。示例使用 2× 的测试种子盘，不会重新执行构建。复跑时请保留首次输出的 `directory` 下的 `report.jsonl`、串口、QMP 和截屏。

```sh
orb -m ubuntu bash -lc '
  set -eu
  root="$PWD/target/mobile/2"
  export MICROSYSTEM_MOBILE=2
  export MICROSYSTEM_MOBILE_KERNEL="$root/target/aarch64-unknown-none-softfloat/release/microsystem-kernel"
  export MICROSYSTEM_DISK_PATH="$root/build/mobile-test-seed.img"
  export MICROSYSTEM_MFSCTL="$root/target/release/mfsctl"
  export MICROSYSTEM_PREVIOUS_DEVICE="$PWD/target/mobile/0.3/device"
  python3 -B scripts/mobile_update.py
'
```

## 启动与恢复契约

1. **准备基线。** 用旧内核启动旧盘副本，通过触屏录入「现场记录」并保存为便签 001。关机、检查文件系统，将已验证的内核和盘分别置入 A 槽。
2. **写非活动槽。** 内核包含 bootfs 和用户态服务。校验版本必须高于当前版本，模型最低允许值为 3，候选值为 4。数据布局限定 `MFS1/MSNOTE1/MSDRAFT1/MSPREF2`。完整复制已确认的 MFS1 快照，核对内核与数据的 SHA-256 和文件系统检查结果。
3. **登记候选。** 控制记录包含已确认槽、候选槽、数据摘要、阶段、尝试余量和代次。临时记录写入并刷盘后，以同目录原子替换方式发布，随后同步目录。控制记录损坏时停止自动选择，要求离线恢复。
4. **试启动。** 每阶段最多两次，转交控制前先扣减并持久化次数。启动过程复用[移动设备驱动](../scripts/mobile-qemu.py)检查服务就绪、首帧、锁屏、触控解锁和操作员。试启动读取 001 并写入 002「你好」，再逐字读回。中断后从已确认盘重新生成试验副本，避免重复应用第一次试启动的写入。
5. **重启确认。** 首次健康检查只登记重启阶段，A 仍为已确认槽。下一次重新核对候选盘摘要、内核和文件系统，启动后读回两篇便签。通过检查并正常关机后才确认 B。迟到的旧代次确认不生效。再做一次确认后的冷启动复查。
6. **失败回退。** 候选不完整、数据不匹配或耗尽次数时，只允许恢复到仍满足最低版本、内核摘要和文件系统检查的已确认槽。试启动的写入不会进入 A。两个槽均不可用时不猜测启动目标。

## 故障点与证据

| 场景 | 注入方式 | 预期选择与数据 |
|---|---|---|
| 版本过低、声明不兼容、入口摘要不匹配 | 分别提交三个无效候选 | 拒绝登记，控制记录不变 |
| 写入中断 | 更新子进程写入半个内核并刷盘后直接退出 | 仍启动 A，001 完整 |
| 切槽前中断 | 新控制文件已刷盘、尚未改名时直接退出 | 忽略临时记录，仍启动 A |
| 切槽后中断 | 更新子进程在控制记录替换并同步目录后退出 | 重新读盘后选 B 试启动，仍未确认 |
| 槽损坏或数据替换 | 登记后截断 B 内核，另一次换入能通过 fsck 的空白出厂盘 | 两种情况均重新选择 A |
| 试启动掉电 | 连续两次在读回 002 后向 QEMU 发送 SIGKILL，不发送关机命令 | A 盘摘要不变，迟到确认被拒，下一次启动 A 只有 001 |
| 正常更新 | 首次启动、重启健康检查、确认后再启动 | B 保留 001 和 002，读回内容与修订均正确 |
| 控制记录损坏 | 截断临时环境中的控制记录 | 明确进入待恢复状态 |

上述矩阵每轮使用 11 次实际 QEMU 启动。报告中的 `update_selection` 包含各次启动选择与预算，`update_trial_cut` 记录强制停止，`update_rollback` 记录回退，`update_commit` 记录确认。只有结尾出现 `update_complete` 且整个命令成功退出才能计为通过。

## 跨版本实测

2026-12-20 在本地 OrbStack Ubuntu 的 btrfs 工作目录中，以 2× AArch64 QEMU 运行上述矩阵。旧内核 SHA-256 前 12 位为 `02b43afee9f4`，新内核为 `63221cc2dc49`。11 次启动均通过就绪和解锁检查，16 次正文读回与 36 次离线文件系统检查均成功。连续两次强制停止后恢复旧内核，旧盘只保留 001。重新更新并确认后从新内核启动，001 和 002 均为修订 1。输入镜像摘要未变。

本地证据位于 `target/mobile/0.4/update/`。其中 `results.json` 汇总启动选择及两份内核摘要，`report.jsonl` 列出检查过程，`SHA256SUMS` 核对记录和截图。该轮使用不同内核，独立于总门禁的同版双槽演练。

## 适用范围

此模型由 Linux 侧的开发工具控制 QEMU。两个槽由普通文件模拟，数据区采取停机复制完整快照的方式，磁盘占用随用户盘大小增加。只覆盖相同数据布局下包含内核和 bootfs 的离线更新。旧盘上的系统资源沿用原副本。模型信任本地输入，摘要用于完整性比对，模拟版本号不具备硬件防回退能力。当前未验证实体板引导器、分区表、整机签名信任链、跨数据格式迁移、存储控制器乱序或扇区撕裂。应用包更新和私有数据回滚见 [Mobile 0.3](mobile-0.3.md)。
