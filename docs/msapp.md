# Mobile 0.3 离线 Mica 应用包

0.3 仅接受由构建时登记的发行者签名、在设备策略里有固定槽位的 Mica 包。签名覆盖清单、入口名、入口摘要和全部源代码。导入包只更新候选文件，用户仍须在设备上确认安装或更新。新版本只有在试启动和数据检查成功后才会替换原有应用及其私有数据。

[Mica 应用 SDK](mobile-sdk.md) · [包编解码](../crates/msapp/src/lib.rs) · [打包与导入工具](../xtask/src/msapp.rs) · [安装事务](../services/fs/src/mobile/apps/state.rs) · [授权和执行](../services/fs/src/mobile/apps.rs) · [移动计划](mobile-plan.zh-CN.md#apps)

## 受管目录

| 槽位 | 应用 ID | 应用 | 版本 1 | 版本 2 |
|---|---|---|---|---|
| 1 | `org.microsystem.capture` | 摘录 | [读取并保存摘录](../assets/mica/mobile-capture-v1.mica) | [增加写回选中文档](../assets/mica/mobile-capture-v2.mica) |
| 2 | `org.microsystem.review` | 校阅 | [统计字数并预览](../assets/mica/mobile-review-v1.mica) | [增加写回复核结果](../assets/mica/mobile-review-v2.mica) |

两款应用的私有数据配额各 4,096 字节。版本 1 声明请求读取用户选中的文档，版本 2 还可请求写入。操作时仍需选择具体文档并取得相应授权。包不能声明任意路径、网络、通知或后台权限。源码必须以以下两行和 LF 换行开头，不接受额外的 `--!` 指令。

```lua
--!mica 1
--!allow gui.window
```

开发包和[默认发行公钥](../assets/msapp/publisher.pub)在仓库中随源码提供。没有随包分发的签名私钥。仅移动构建将[四个样例包](../assets/msapp/tests/)写到 `/.system/managed/<槽位>-<版本>.msapp`。预置前校验签名、槽位、版本和入口与源文件的一致性。测试用的篡改包和试启动失败包仅在主机的故障验证流程使用。

## 验证和分发

所有命令从仓库根目录发起，在本地 OrbStack 的 Ubuntu 中运行。工具需要已配置的 Rust 工具链。默认导出经过核验的四个原始包，目标文件已存在时会拒绝覆盖。

```sh
orb -m ubuntu bash -lc '
  set -eu
  cargo test --locked -p microsystem-msapp
  cargo build --locked -p xtask
  out=$(mktemp -d)
  target/debug/xtask msapp examples "$out"
  target/debug/xtask msapp verify "$out/1-2.msapp"
  echo "$out"
'
```

向已有的 **关机状态** MFS1 移动镜像导入单个包时，先复制一份镜像。以下示例使用默认 2× 构建生成的磁盘，在单独目录里操作副本。

```sh
orb -m ubuntu bash -lc '
  set -eu
  work=$(mktemp -d)
  cp target/mobile/2/build/microsystem.img "$work/staged.img"
  cargo run --locked -p xtask -- msapp import "$work/staged.img" assets/msapp/tests/1-2.msapp
  echo "$work/staged.img"
'
```

`import` 在打开镜像前先验证包，根据签名覆盖的槽位和版本决定目的文件。工具将验证过的内存副本传给 mfsctl，写入前后都做离线文件系统检查。离线导入不能修改运行中应用的入口。要测试导入后的候选包，请用相同信任配置的内核直接启动该副本，避免重新执行默认预置把候选文件换回开发包。

## 使用独立的企业发行身份

以下是完全隔离的演练。工具生成 32 字节原始 Ed25519 签名种子和 32 字节公钥。种子文件权限为 0600。命令在临时目录新建一份源码副本，替换副本的公钥，生成四份由新发行者签名的包，然后用同一公钥重新构建验证器。原工程、原密钥和原盘均不修改。

```sh
orb -m ubuntu bash -lc '
  set -eu
  umask 077
  lab=$(mktemp -d)
  mkdir "$lab/src" "$lab/packages"
  cp -a .cargo Cargo.toml Cargo.lock rust-toolchain.toml assets crates services scripts xtask "$lab/src/"
  cd "$lab/src"
  cargo build --locked -p xtask
  target/debug/xtask msapp keygen "$lab/offline.seed" "$lab/public.bin"
  for slot in 1 2; do
    if [ "$slot" = 1 ]; then name=capture; else name=review; fi
    for version in 1 2; do
      target/debug/xtask msapp pack "$lab/offline.seed" "$slot" "$version" \
        "assets/mica/mobile-$name-v$version.mica" "$lab/packages/$slot-$version.msapp"
    done
  done
  rm "$lab/offline.seed"
  cp "$lab/public.bin" assets/msapp/publisher.pub
  cargo build --locked -p xtask
  for file in "$lab/packages"/*.msapp; do target/debug/xtask msapp verify "$file"; done
  echo "$lab"
'
```

演练完成即移除新建的临时种子。实际分发时由独立签名环境保管企业签名种子，只将公钥和签名后的包交付给构建环境。若修改示例应用，应使用自己的发行身份重新签名。在演练输出的 `src` 目录内使用 `MICROSYSTEM_MSAPP_DIR="$lab/packages" scripts/mobile.sh build` 构建匹配设备，变量 `lab` 需指向刚才打印的绝对目录。候选目录必须同时含四个既定文件名，不能用更改文件名的方式增加新的槽位。

0.3 每个镜像只固定一个发行公钥。更换公钥需要重建验证工具和系统镜像。应用私有目录同时绑定用户、发行公钥及应用 ID，因此轮换发行者不会自动继承原发行者的数据。此版本未提供多组织证书链、在线吊销、密钥托管或跨发行者的数据迁移。开发脚本原始字节及默认签名测试在默认公钥配置下核对，企业构建应另用自己的包验收。

## MSAPP01 二进制格式

单一入口，无压缩、外部路径引用或归档解包。包上限为 16 KiB 加 512 字节。整数是 32 位小端无符号数，偏移从零计。

| 起始偏移 | 长度 | 内容 |
|---:|---:|---|
| 0 | 8 | `MSAPP01` 后跟一个零字节 |
| 8 | 32 | 发行公钥，必须匹配编译进镜像的信任公钥 |
| 40 | 32 | 依次为槽位、版本、数据格式版本、文档权限、私有数据配额、最低 SDK、后台用途和入口长度 |
| 72 | 32 | 入口源码的 SHA-256 原始值 |
| 104 | 可变 | 应用 ID、`mica` 和 `app/main.mica`，各以零字节结束 |
| 入口 | 1–16,384 | 完整的 UTF-8 Mica 源码，长度必须与头部声明一致 |
| 最后 64 字节 | 64 | Ed25519 签名，覆盖其前的全部字节 |

SDK 固定为 1，后台用途为 0。数据格式版本与应用版本相同。文档权限位 0 对应读，位 1 对应写，当前版本 1 和 2 分别只接受 1 和 3。分发工具和 MFS 服务共享同一解码器。签名、发布者、元数据、资源摘要、长度或脚本指令任一不符即拒绝。静态校验不会执行 Mica 源码，运行错误仍由试启动处理。升级失败和主动回滚都须核对程序、私有数据版本和用户文档。
