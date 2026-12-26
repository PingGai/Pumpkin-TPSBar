# TPSBar

[简体中文](README.md) | [English](README.en.md)

TPSBar 是一个面向 Pumpkin 服务端的 Rust/WASM 插件。玩家可用 `/tpsbar` 独立切换自己的性能 BossBar，并选择个人进度指标；选择会写入插件私有数据目录，并在重新登录或重启后保留。

![TPSBar 效果展示](assets/screenshots/tpsbar-example.png)

本项目是由 PING 监督、设计功能并负责发布、由 **LLM 生成代码**的第三方 Pumpkin 插件，与 PumpkinMC 官方组织无隶属、赞助或背书关系。

```text
TPS: 20.00  MSPT: 19.24 ms  PING: 8 ms
```

界面布局参考 Purpur 的 TPSBar 使用习惯。

当前版本线 **`0.4`**（**`v0.4+0.3.1`**）适配 **Pumpkin `0.3.1`**（`0.3.1+26.4.1-26.70`，`pumpkin:plugin@0.2.1` / WASIp3）。Pumpkin `0.3.0`（宿主接口 `0.2.0`）**不兼容** `0.2.1` WIT 构建；Pumpkin `0.2.1` 服务端请继续使用 **[v0.3+0.2.1](https://github.com/PingGai/Pumpkin-TPSBar/releases/tag/v0.3%2B0.2.1)**（上一版本为 [v0.2+0.2.1](https://github.com/PingGai/Pumpkin-TPSBar/releases/tag/v0.2%2B0.2.1)）。

## 功能

- 默认关闭，只对主动执行 `/tpsbar` 的玩家显示。
- 每名玩家拥有独立 BossBar、Ping、进度指标和持久化开关状态。
- `/tpsbar empty=toggle` 与 `/tpsbar` 都可切换开关；只有显式使用 `empty=toggle` 时提示可以省略子命令，直接使用 `/tpsbar` 只反馈开关结果。`empty=toggle` 会进入客户端命令补全。
- 从 Pumpkin 官方接口读取 TPS、MSPT 与 Ping，不修改世界、游戏逻辑或其他插件状态。
- BossBar 血条默认按 MSPT 填充：`50 MSPT` 时填满；可在配置或 `/tpsbar by mspt|tps|ping` 间切换进度指标。
- TPS、MSPT、Ping 的数值按健康程度分别着色；标签和单位保持浅灰色。
- 默认每 20 tick 刷新一次；一次采样服务全部已启用玩家，且仅在标题、进度或颜色实际变化时向宿主发包，减少冗余通信。
- 玩家重生或跨世界传送后自动重新挂载 BossBar，避免 Java 与 Bedrock 客户端丢条或残留旧条。
- 默认仅 Pumpkin 权限等级 3（管理员）及以上可用。
- 内置简体中文和英文消息，按客户端 locale 选择，未知语言回退到配置语言。
- 插件卸载、玩家离线或权限被撤销时，只移除本插件持有的 BossBar。

## 权限

| 节点 | 默认值 | 用途 |
| --- | --- | --- |
| `tpsbar:command.toggle` | `op level 3` | 切换自己的 TPSBar 和个人进度指标 |

Pumpkin 权限 WIT 将权限节点定义为完整名称（例如 `minecraft:command.gamemode`）。注册时会原样使用节点字符串；本插件注册 `tpsbar:command.toggle`，格式为 `插件命名空间:节点`，不是 Bukkit/Paper 常见的点号格式。默认操作等级可在配置中设为 `0..4`；设为 `0` 等同普通玩家默认可用。

## 配置与数据

首次加载会在 Pumpkin 分配给插件的私有数据目录中生成 `config.toml`。完整默认值见 [`assets/config.default.toml`](assets/config.default.toml)。

MSPT 默认颜色区间：

- `[0, 35)`：绿色
- `[35, 50)`：黄色
- `[50, 80)`：金色
- `[80, +∞)`：红色

BossBar 进度默认配置为：

- `bar.metric = "mspt"`：MSPT 达到 `bar.mspt_full`（默认 50）时填满。
- `bar.metric = "tps"`：沿用目标 TPS（默认 20）作为满条值。
- `bar.metric = "ping"`：Ping 达到 `bar.ping_full`（默认 200）时填满。

有权限的玩家可执行 `/tpsbar by mspt`、`/tpsbar by tps` 或 `/tpsbar by ping` 选择自己的进度指标，其他玩家不受影响，选择会跨重新登录和重启保留。`bar.metric` 是没有个人选择时的默认值；`by` 不会自动开启已关闭的 TPSBar。

血条颜色始终依据 MSPT，进度长度依据个人指标。TPS 来自 Pumpkin 对最近约 100 tick 平均 MSPT 的换算，并限制到 `target_tps`；它不代表固定 1 / 5 / 15 分钟采样窗口。刷新周期按 tick 计算，服务端卡顿时两次刷新之间的实际时间会变长。配置读取与状态读取均限制为最大 `1 MiB`，并校验 `fallback_locale` 与 `thresholds.tps.yellow_below <= target_tps`。

状态文件采用带 schema 版本的 JSON（schema 1）。0.4 可直接读取 0.2/0.3 的玩家开关与个人指标数据（并自动规范化大写或带连字符的 UUID 键），缺少个人指标字段时使用配置默认值。保存使用同步后的临时文件与备份恢复流程，主状态文件损坏时可恢复有效备份（包括备份轮换中断留下的副本）。如果已有状态文件全部不可用，插件会停止加载或保存并保留原文件；管理员应恢复有效备份，或先移走损坏文件再重试。升级前建议备份整个插件私有数据目录；降级到 0.2 后再次保存会丢弃 0.3 及以后版本的个人指标字段。

## I18N 策略

TPSBar 根据每名玩家客户端上报的 locale 在 `zh_cn` 和 `en_us` 之间选择，其他语言使用配置的 `fallback_locale`。语言 JSON 顶层先放 `player`（玩家可见消息、标签），再放 `diagnostic`（控制台、日志、配置和存储错误）；后台诊断使用配置语言，配置无法解析或 `fallback_locale` 不受支持时使用内置中文默认值。保存失败时，玩家只收到友好提示，路径和底层错误进入后台日志。语言文件编译进 WASM，修改后需要重新构建。

命令权限由 Pumpkin 在进入插件处理器前检查；无权限玩家的未知命令/语法反馈由宿主提供。插件自身的语言文件不能替换这部分上游文本。

## 构建

要求 Rust 1.100 或更高版本，并安装 `wasm32-wasip3` 目标。项目通过 `rust-toolchain.toml` 固定为已验证的 Rust 1.100.1：

Plugin API 固定在 Pumpkin `0.3.1+26.4.1-26.70` 标签提交 `07c5eb107981e8d8128d55bffa96ed9d1b480b6d`（`pumpkin:plugin@0.2.1` 异步 WIT / WASIp3），本地与 CI 构建都会使用这份上游代码。

```powershell
rustup target add wasm32-wasip3
rustup run 1.100.1 cargo fmt --all -- --check
rustup run 1.100.1 cargo test --locked --target x86_64-pc-windows-msvc
rustup run 1.100.1 cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
rustup run 1.100.1 cargo clippy --locked --target wasm32-wasip3 --all-targets -- -D warnings
rustup run 1.100.1 cargo build --locked --release
```

`.cargo/config.toml` 已将默认目标设为 `wasm32-wasip3`。`build/version.txt` 是唯一的发布线版本来源，当前为 `0.4`；Cargo 元数据固定为 `0.4.0`。Cargo 原始构建产物位于 `target/wasm32-wasip3/release/tpsbar.wasm`。

本地开发构建可运行 `.\build\build.ps1`，生成 `tpsbar-0.4.0-dev.<12位UTC时间戳>+0.3.1.wasm` 与同名 `.zip` 到 `publish/`。正式构建可运行 `.\build\build.ps1 -Release -OutputDirectory ..\..\OUTPUT\tpsbar`，生成 `tpsbar-v0.4+0.3.1.wasm` 与 `tpsbar-v0.4+0.3.1.zip`，随后可运行 `.\build\verify.ps1 -ArtifactDirectory ..\..\OUTPUT\tpsbar -ExpectedVersion v0.4+0.3.1` 校验产物并生成 `SHA256SUMS.txt`。完整 ZIP 分发包包含同名 WASM、主许可证、`NOTICE` 和第三方许可证。

GitHub Actions CI/CD 流水线会在 push、Pull Request 和手动触发时自动运行格式检查、单元测试、主机与 WASM 目标的严格 Clippy、构建与一致性校验，并上传 `.wasm`、`.zip` 和 `SHA256SUMS.txt`；推送匹配的 `v*+*` 标签（如 `v0.4+0.3.1`）时会自动校验并发布双语 GitHub Release 与校验和文件。

### Pumpkin 兼容性

[PumpkinMC](https://pumpkinmc.org/) 跨平台支持：

- **`v0.4+0.3.1`**：支持 Pumpkin **`0.3.1`**（`0.3.1+26.4.1-26.70`，`pumpkin:plugin@0.2.1`，WASIp3）。**不支持** Pumpkin `0.3.0`（其宿主仅提供 `pumpkin:plugin@0.2.0`）。
- **`v0.3+0.2.1`**：支持 Pumpkin **`0.2.1`**。

## 安装

在 Pumpkin 可执行文件所在目录打开终端，运行以下命令通过 PPM 安装：

```powershell
ppm install 0Y9WQt4l
```

也可以将 Release 中对应 Pumpkin 版本的 `tpsbar-v0.4+0.3.1.wasm`（或 Pumpkin 0.2.1 对应的 `tpsbar-v0.3+0.2.1.wasm`）放入 Pumpkin 的插件目录并启动服务端。下载后可使用 `SHA256SUMS.txt` 校验文件完整性。

首次加载（以及在 Pumpkin `0.3.1+` 中更新/替换 `.wasm` 后，因为宿主按插件 `.wasm` 的 SHA-256 哈希逐项记录权限批准）时，Pumpkin 会逐一请求批准插件的两个私有数据目录权限。插件只申请：

- `fs.read.data`
- `fs.write.data`

它不申请网络、系统信息或插件私有目录之外的文件访问权限。

## 兼容性

- Java 客户端：支持标题中的分段富文本颜色，重生与切换维度后自动恢复显示。
- Bedrock 客户端：Pumpkin 当前会将 BossBar 标题转换为纯文本，数字仍可显示，BossBar 本身的颜色仍会变化，但标题分段颜色可能丢失；维度切换后会自动重新挂载 BossBar。
- TPS 会按配置的目标 TPS 封顶，避免官方 `1000 / MSPT` 原始值在低 MSPT 时显示为超过 20。

## 免责声明

- **个人兴趣与自用项目**：本项目是作者出于个人兴趣与自用目的开发的开源项目，并非商业产品，不承诺长期维护、即时修复或特定功能的支持。
- **非恶意、无破坏性承诺**：本插件是只读的性能状态展示工具，不包含任何恶意、后门或破坏性逻辑，仅申请插件私有数据目录的最小权限（`fs.read.data`、`fs.write.data`），不访问网络，不修改世界、玩家存档或其他插件状态；所有源码公开且可由用户自行审计与构建。
- **按“现状”提供与责任限制**：本软件依据 [Apache License 2.0](LICENSE) 按“现状”（"AS IS"）提供，不附带任何明示或暗示的担保（包括但不限于适销性、特定用途适用性或无故障保证）。因使用、修改或无法使用本插件而产生的任何直接或间接风险与损失，作者及贡献者均不承担任何责任。
- **独立第三方声明**：本项目为第三方插件，与 PumpkinMC 官方组织、Minecraft 及 Mojang AB 无任何隶属、赞助或背书关系。

## 许可证

Copyright 2025-2026 PING

项目使用 [Apache License 2.0](LICENSE)。第三方依赖摘要见 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)，许可证正文归档在 `LICENSES/`。更新锁文件后运行：

```powershell
./scripts/update-licenses.ps1
```
