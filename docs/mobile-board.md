# Mobile 0.4 · ARM64 参考板选型

**0.5 的首个有线供电移植目标选用 TI SK-AM62B-P1，限定 PCB 丝印 PROC142B、装配号 002，配套 SK-LCD1 触屏。** 网络扩展选 M.2-CC3301。选型依据截至 2026-12-20 的公开资料。未购板、上电、刷写或修改硬件。所有实机能力均待验证。

选择这套组合，主要因为[主板资料](https://www.ti.com/tool/SK-AM62B-P1)明确给出四核 64 位 Cortex-A53、2 GB DDR4、USB 串口、板载 XDS110 调试器及可移除启动介质，[屏幕资料](https://www.ti.com/tool/SK-LCD1)又明确列出这块主板。可以围绕一套固定硬件分别定位启动、输入、存储和供电问题。10.1 英寸套件用于验证驱动和交互，不能代表手持设备的重量、续航或温升。

**板卡版本决定了能验证的范围。** 对照 [TI 的板号与装配表](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-89DDFBFB-3F4F-47F0-A5A2-1B437BA9894F)，同一订货号有 A、B 两种 PCB。TI 记录了 [Rev A 上电后触控可能不可用](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-F7B54A2C-782D-4151-9010-61C8D0C3A9E5)，因此优先选 B 版验证显示和输入。B 版另有 [PMIC 使能信号布线问题](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-ABCA5D03-36E2-4525-8D20-5CC476A81C78)，影响 Partial IO 及其他低功耗模式。官方处理涉及硬件返工和永久更改 PMIC 非易失配置。**原板的深度休眠与便携发布保持阻塞**，本计划不执行返工或永久写入。

## 六项准入证据

| [计划 6.3](mobile-plan.zh-CN.md#platform) | 已查明的资料 | 尚须验证及处理 |
|---|---|---|
| 可引导、可恢复 | [TI 启动模式](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-EA165AEA-80DD-4777-AF04-3F0F945C455C)说明 SW1、SW2 与 SD 启动。[U-Boot AM62 文档](https://docs.u-boot.org/en/latest/board/ti/am62x_sk.html)区分不同芯片状态所需的启动文件，并说明 USB DFU 恢复。地址依据为 [AM625 技术参考手册第 2 章](https://www.ti.com/product/AM625)和 [TI 参考设备树](https://git.ti.com/cgit/ti-linux-kernel/ti-linux-kernel/tree/arch/arm64/boot/dts/ti/k3-am62x-sk-common.dtsi?h=09.01.00.008) | 核对实物版本、启动固件、DDR 与保留区。先用独立 microSD 及未改动的恢复介质验证串口与恢复。未确认可恢复前，不向板载启动存储写入 |
| 可显示、可操作 | [SK-LCD1 手册表 2-1](https://www.ti.com/lit/pdf/spruj67#page=5)列出 I²C、触摸中断与复位线。[TI 的 Microtips 设备树](https://git.ti.com/cgit/ti-linux-kernel/ti-linux-kernel/tree/arch/arm64/boot/dts/ti/k3-am625-sk-microtips-mf101hie-panel.dtso?h=09.01.00.008)描述双路 OLDI、ILI251x 地址 0x41 和 GPIO 扩展器下降沿中断。[面板时序](https://github.com/TexasInstruments/ti-linux-kernel/blob/ti-linux-6.12.y/drivers/gpu/drm/panel/panel-simple.c#L2903-L2928)与[触控读包参考](https://github.com/torvalds/linux/blob/v6.12/drivers/input/touchscreen/ili210x.c#L213-L282)可交叉核对 | 锁定实物面板后缀、控制器、时钟、复位和总线地址。实测首帧、边角、滑动、中断确认、熄屏与恢复。首轮单指，面板支持十点不等于系统已实现多点 |
| 可持久化 | [TI 存储接口说明](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-3B54B2C3-7B47-4156-8524-004171523197)列出 MMC0 上的 eMMC 以及部分 Rev A 批次的容量变化。MMC1 接 microSD，详见[板卡手册 2.1.6.11.3](https://www.ti.com/document-viewer/lit/html/SPRUJ40F) | Rev B 的实际料号和容量须由实物确认。核对缓存、刷盘、写入顺序及断电边界。先在可替换介质上演练 MFS1 重启和系统槽位恢复，暂不承诺物理掉电一致性 |
| 可联网和分发 | [TI 的 CC33x1 接入指南](https://software-dl.ti.com/processor-sdk-linux/esd/AM62X/latest/exports/docs/linux/How_to_Guides/Target/How_To_Enable_M2CC3301_in_linux.html)明确列出该主板、M.2 Key E、SDIO 及 R6 需装配 10 kΩ 电阻的条件。[TI 驱动和固件发布页](https://www.ti.com/tool/download/CC33XX-LINUX-MPU)区分驱动、固件、PHY 和 RAM 引导程序 | 到货核对 R6 与模块版本。逐个确认二进制来源、版本、条款及再分发许可，再验证 SDIO、中断、重新连接和旧连接失效。未确认前只验证离线功能，不随镜像附带这些固件 |
| 可管理功耗 | [板级电源图](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-A78FDAB8-D516-44DE-B809-440BBC125405)、[测试点](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-4219375F-2BCF-4DAE-8AA7-01C9A46395D8)和 [INA231 电流监测](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-AB002FC0-42FE-4EAA-8AF4-6C604E6D92EE)可定位供电和测量路径。[TI 的功耗测量报告](https://www.ti.com/lit/pdf/spradg1#page=19)说明供电轨测量口径 | 逐项核对 PMIC 型号、采样地址和分流电阻。板载测量不能替代含背光与无线模块的整机输入测量。电池、充电、温度校准、待机与唤醒均未验，Rev B 低功耗问题单独阻塞 |
| 可持续维护 | [TI 产品页](https://www.ti.com/tool/SK-AM62B-P1)列出调试器和开发工具，[板卡手册第 3 章](https://www.ti.com/document-viewer/lit/html/SPRUJ40F)逐版记录已知问题 | 供应周期、指定装配号能否持续采购、备用屏和替代无线模块均待确认。按批次记录 PCB、装配号、面板、固件与镜像摘要。版本变动重新核对六项条件，不自动继承结论 |

## 进入 0.5 前的移植缺口

1. **启动地址与串口。** 现有 [AArch64 链接脚本](../crates/kernel/linker.ld)将内核放在 `0x40200000`，[启动汇编](../crates/kernel/src/arch/aarch64/boot.S)在缺少 DTB 指针时回退到 `0x40000000`。TI 参考设备树中 DDR 从 `0x80000000` 开始，串口为 MAIN_UART0、115200 8N1。[TI 的 SoC 描述](https://git.ti.com/cgit/ti-linux-kernel/ti-linux-kernel/tree/arch/arm64/boot/dts/ti/k3-am62-main.dtsi?h=09.01.00.008)列出 GICv3 和 TI UART。需单独处理板级映射、固件保留区和[串口寄存器](../crates/kernel/src/uart.rs)。QEMU 成品包不可直接写板。
2. **原生设备和隔离。** [当前启动链](architecture.md#boot-and-address-spaces)依赖 VirtIO PCI 和 SMMUv3。须逐项核实真实中断、时钟、电源域和 DMA 隔离，先接入存储，再接显示与触控。缺少隔离依据时保持相关设备不可用。音频可从 [TI 的 McASP、TLV320AIC3106 与耳麦接口](https://www.ti.com/document-viewer/lit/html/SPRUJ40F/GUID-4331A35B-ACB0-4EBF-A451-1E3E6035FDC7)开始核对。
3. **屏幕与内存。** 1920 × 1200 的紧排 XRGB8888 单帧需要 9,216,000 字节，即 2,250 个 4 KiB 页，已超过[当前单区 2,048 页上限和移动 GUI 池 1,792 页](../crates/kernel/src/service_runtime.rs)。优先评估保留 1600 × 720 横屏画布并由显示控制器居中输出，若可用则左、上偏移分别为 160、240 像素，边框触控不投递。显示平面不支持此方案时，先重算映射和页池预算，再决定分区缓冲方式。

[V14 实机验收](mobile-plan.zh-CN.md#verification)仍待单独授权与确定环境。只有取得实板启动、触控、网络恢复、存储断电、温控及休眠记录，才可更新相应结论。
