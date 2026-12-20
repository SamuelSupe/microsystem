# MicroSystem 命令手册

[返回项目首页](../README.zh-CN.md) · [English](commands.md) · [运行与排错](runbook.md) · [移动设备](mobile-0.4.md)

在仓库根目录执行 Make 命令，先用 `docker context show` 确认当前上下文为 `orbstack`。以下示例使用默认 AArch64 配置。也可用 `make ARCH=riscv64 run` 或 `make ARCH=x86_64 gui` 切换架构。本文中的 `text` 代码块在来宾串口中输入。用 `shutdown` 正常关机。具体权限取决于当前账户和设备配置。

## 串口与文件

```sh
make run
```

文件系统命令支持绝对路径和相对于 `cd` 工作目录的路径，同时支持简写和显式 `fs` 命名空间。可用命令包括
`ls/list`、`cat/read`、`stat`、`touch/create`、`cp`、`write`、`append`、`mkdir`、
`rmdir`、`mv/rename`、`rm/remove/unlink`、`fsync` 和 `sync`。文件传输受
4 KiB 文件系统共享帧限制。

文件命令的完整参数可用单引号或双引号包围。例如可输入 `write "work notes" "hello"`、
`append "work notes" " world"`、`grep "hello world" "work notes"`。
引号不执行转义、变量展开或参数拼接。`append` 会创建不存在的文件，并在一次
文件系统服务请求内追加内容。持久化仍需 `fsync` 或 `sync`。
`mv 文件 目录` 会移动到该目录下，并拒绝覆盖已存在的目标。

串口 shell 的完整命令面还包括 `help`、`pwd`、`cd`、`echo`、`clear`、
`history`、`ps`、`kill`、`wait`、`uptime`、`sleep`、`date`、`free`、
`sysinfo`，以及 `head`、`tail`、`wc`、`hexdump/xxd`、`grep`、`find`、
`tree`、`du`、`df`。网络命令为 `curl`、`nslookup`、`netstat`、`net`，程序命令为
`run`、`mica`，系统命令为 `exit`、`shutdown`、`poweroff`、`reboot`。
`fs <command>` 暴露相同的文件系统命名空间和别名。支持有界选项
`head/tail -n N`、`mkdir -p`、`cp -r`、`rm -r`。

## SQL 数据库

```text
sql CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT NOT NULL)
sql INSERT INTO users VALUES (1, 'Alice')
sql SELECT * FROM users WHERE id = 1
```

支持的子集包括 `CREATE`、`DROP`、`INSERT`、`SELECT`、`UPDATE`、`DELETE`，以及
`INTEGER`、`TEXT`、`BOOL`、`NULL`、primary key 和 `NOT NULL` 语义。每条语句
上限为 4 KiB，数据库全局最多 4,096 行。写入语句以一个有界 MFS1 snapshot
事务提交到 `/.system/db/main.db`。snapshot 损坏或不可用时，服务仍保持
`Ping` 在线，但会禁用 SQL 执行，不会静默替换数据库。完整 wire contract 与存储边界见
[`docs/abi.md`](abi.md) 和 [`docs/architecture.md`](architecture.md)。
该服务不兼容 SQLite。

## HTTP 请求

串口的 `curl` 命令支持 HTTP/HTTPS
GET、`-i`/`--include`、`-s`/`--silent`，以及写入绝对 MFS 路径的原子
`-o`/`--output`。

```text
curl -i https://example.com/
curl -s -o /data/response https://example.com/
```

它只通过 `net.browse` broker 执行 GET。HTTP 是明文路径，HTTPS 使用带证书、
主机名和时间校验的受信任 TLS 路径。响应上限为 32 KiB。串口输出要求正文
是 UTF-8，`-o` 会把响应原子写入绝对 MFS 路径并 fsync。原始 TCP/UDP、
POST/PUT/PATCH/DELETE 以及低层 TLS broker 不属于该命令边界。

## 服务、账户与恢复

GUI Terminal 与串口 shell 共享文件系统 parser、别名、引号参数、工作目录路径
解析和 MFS broker 行为。GUI Terminal 还提供真实应用进程列表 `ps`、`kill/wait`、
系统与时间信息、历史记录、`netstat` 和电源控制。DNS、curl、SQL 和 Mica
执行通过串口 shell 使用。

两个终端均支持 `service list`、`service status NAME`、`service stop NAME` 和
`service restart NAME`。init 按依赖顺序恢复服务，并限制重试次数。GUI Terminal
的 `sleep`/`wait` 异步执行，可用 Ctrl+C 中断，期间仍能操作桌面。原生进程
容量为 16。堆与匿名区域按需分配，分配器支持超出初始堆的分配及回收。
`make test-perf` 在独立磁盘副本上测量桌面启动、空闲 IPC、八次写入与同步，
并在存储服务重启后核对数据。测试条件和结果见[性能与稳定性验证](desktop-performance.md)。
运行 `MICROSYSTEM_BENCH_SSH=1 make test-perf` 可同时测量已登录 SSH 会话的空闲开销和命令响应时间，
详见[系统对照报告](system-performance.md)。

`make test-recovery` 使用独立磁盘副本验证服务恢复与命令中断。
`make test-flush` 延迟两次刷盘，再挂起下一次刷盘，检查提交时机、故障恢复、内容读回和离线一致性。
`make test-soak` 循环验证原子写入、原生程序执行和网络恢复，默认运行 12 轮，
可用 `MICROSYSTEM_SOAK_ROUNDS=240 make test-soak` 延长测试。
整体功能完善进度见[工作清单](../.workflow/os-maturity/plan.md)。

账户、角色、文件/进程所属用户、公钥管理、SSH 主机密钥轮换与本地审计见
[账户契约](identity.md)。可用命令包括 `user list`、`whoami`、
`user add alice operator`、`user key-add alice HEX`、`user switch alice` 和
`user audit`。`make test-identity` 使用独立磁盘验证。串口是受信任的 root
管理入口，远程登录只支持 Ed25519 公钥。退出桌面切换到只读 guest。

## 安装与回滚静态 ELF

```text
app install example v1 /.system/examples/native/counter.elf 64 stats
app run example
app update example v2 /.system/examples/native/counter.elf 64 all
app rollback example
app info example
```

每个版本保存 ELF 校验和及能力授权，启动前重新校验。更新不影响已运行
进程的镜像。`64` 表示初始 1 MiB 堆之外最多 64 页匿名内存，`stats` 授予
系统计数器读取权限，`all` 授予计数器及随机数读取权限。`app exec /绝对路径`
可运行未安装的静态 ELF，使用默认内存预算及空的信息能力授权。

## 桌面与 Mica

Mica GUI 应用支持四个独立窗口、共享 UTF-8 剪贴板和基础拼音输入
（Ctrl+Space）。Ctrl+A 后 Ctrl+C/X/V 操作输入框选区。Terminal 用
Ctrl+Shift+C/V 复制和粘贴当前输入行。`make test-desktop` 验证重复窗口
生命周期、剪贴板及中文编辑。边界和可编辑词典见 [桌面文档](gui.md)。

运行 GUI profile。QEMU 命令会打印 VNC/QMP 端点。默认 VNC 端口是 `5900`。

```sh
make gui
```

在串口试用下列 Mica 脚本。带 `--gui` 的示例需要图形桌面。

```text
mica -e 'print(40 + 2)'
mica --gui --timeout 86400s --allow gui.window /mica/gui-counter.mica
mica --gui --timeout 86400s --allow gui.window --allow net.browse \
  --allow fs.write:/data \
  /.system/examples/mica/browser.mica -- https://example.com/
```

Reader 最多跟随 8 次 HTTP(S) 重定向。点击 Save 可将不超过 32,512 字节的原始
响应原子保存到 `/data`。网页中的链接仍限制为同源。
