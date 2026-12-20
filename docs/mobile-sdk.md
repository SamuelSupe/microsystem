# MicroSystem Mobile 0.3 · Mica SDK 1

受管应用使用 `require("mobile").run(title, handler)`。系统负责选择文档、展示权限、管理窗口和写入数据。应用接收纯文本并返回处理结果，无法选择路径、修改授权对象或向回调注入文件句柄。首版支持两个企业登记的应用 ID，见[离线签名和分发](msapp.md)。

## 最小应用

以下示例适用于只读文档的应用版本。第一行从文件起始位置开始，清单只声明 `gui.window`。示例保留最近一次选中文档的开头 80 个 Unicode 标量。应用应为正式发布的数据添加版本标记。

```lua
--!mica 1
--!allow gui.window

local mobile = require("mobile")
local string = require("string")

mobile.run("短摘录", function(action, input, current)
    if action == "start" then
        if input == "" then return "", "选择一篇便签" end
        return input, string.sub(input, 1, 80)
    elseif action == "import" then
        local excerpt = string.sub(input, 1, 80)
        return excerpt, excerpt
    end
    return nil, "当前版本只读"
end)
```

## 回调契约

| 事件 | `input` | 返回值一 | 返回值二 |
|---|---|---|---|
| `start` | 本应用的私有数据，首次启动为空串。升级时可能来自上一版本 | 本次会话使用的私有数据。试启动时交由系统确认迁移 | 首屏文本 |
| `import` | 用户已授权读取的一篇文档正文 | 需要保存的私有数据 | 应用预览 |
| `export` | 空串 | 待用户确认写回的正文 | 应用预览 |

- `current` 初值为空串。SDK 保存本会话最近成功回送的 `start` 或 `import` 数据，用于后续导出。导出不会替换这份数据。回调如需拒绝操作，返回 `nil, "原因"`。空字符串是有效数据。
- 输入、私有数据和写回正文各限 4,096 个 UTF-8 字节，预览限 512 字节，禁止 NUL。写回正文还受便签格式和修订检查约束。超长回复被拒绝，不会静默截断。对文本截取时要区分 Mica 字符索引与存储的字节上限。
- 私有数据与用户文档独立。成功回送只说明结果已交给窗口服务，持久化以系统最终提示为准。私有数据保存失败时系统结束本次会话，重新打开时以文件服务返回的已提交快照为准。
- 选择器授予的是特定文档、操作类型和期限内的访问。仅声明可写不会自动得到写入权。应用无需自行处理用户拒绝、撤销和过期，窗口服务不会把未获准的内容送给回调。已导入应用的数据按私有数据管理。
- 每次仅处理一个事件。系统关闭窗口时 SDK 退出事件循环。不要依赖进程常驻或在关闭回调里提交数据。图形会话仍受 Mica 的堆、指令数和时间预算约束。

## 两个示例与数据迁移

| 应用 | 1 版数据 | 2 版迁移和导出 |
|---|---|---|
| 摘录 | [脚本](../assets/mica/mobile-capture-v1.mica)用 `A1\n` 标记文档开头 480 个字符 | [脚本](../assets/mica/mobile-capture-v2.mica)迁移到 `A2\n`，导出形如「摘录 · 现场记录」 |
| 校阅 | [脚本](../assets/mica/mobile-review-v1.mica)用 `B1\n` 标记完整正文的字符数和开头 480 个字符 | [脚本](../assets/mica/mobile-review-v2.mica)迁移到 `B2\n`，导出形如「已复核 · 4 字 · 现场记录」 |

两个示例均保留空状态。2 版可重复读取自己的数据或升级原格式，1 版拒绝读取 2 版数据。回滚时系统向旧程序提供相应的旧数据快照。两个程序对不属于自己格式的标记均返回错误，系统不会用失败的迁移结果确认新版本。

## 开发验证

在本地 OrbStack 的 Linux 机器内运行以下命令。测试使用[实际 SDK](../services/mica/src/gui/app.mica)与四个示例脚本，由 Mica VM 执行并模拟窗口事件，覆盖中文与四字节字符、升级后重复导出、格式拒绝、回调拒绝导入及关闭后从已提交数据重建。

```sh
orb -m ubuntu bash -lc 'cargo test --offline --locked -p microsystem-mica --test mobile_sdk'
```

窗口事件模拟不包含磁盘、进程或权限校验。实际设备另由 [V11](mobile-plan.zh-CN.md#verification) 验证。SDK 会话由 init 根据登记的应用 ID 启动，MFS 只向受管进程返回已验证的入口快照。窗口服务与 Mica 的[消息处理](../services/mica/src/gui/mobile.rs)以窗口号和序列匹配请求，SDK 隐藏内部协议。应用只依赖上方的 `mobile.run` 接口。
