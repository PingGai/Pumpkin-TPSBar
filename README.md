# TPSBar

[简体中文](README.md) | [English](README.en.md)

TPSBar 是一个面向 Pumpkin 服务端的轻量级 Rust/WASM 性能 BossBar 插件。玩家可以独立开关自己的性能条、选择血条进度指标，并在 20 种语言中自由切换；所有个人设置都会持久化保存，跨重连和重启有效。界面布局参考 Purpur 的 TPSBar 习惯。

![TPSBar 效果展示](assets/screenshots/tpsbar-example.png)

```text
TPS: 20.00  MSPT: 19.24 ms  PING: 8 ms
```

## 功能

- 默认关闭，仅对主动开启的玩家显示；开关状态、进度指标与语言偏好按玩家独立保存。
- TPS、MSPT、Ping 数值按健康程度分别着色；血条颜色反映服务端 MSPT 状态，血条长度跟随玩家自选的进度指标（`mspt` / `tps` / `ping`）。
- 内置 20 种标准 IETF BCP 47 语言，自动识别 Java/Bedrock 客户端语言，也支持随时通过 `/tpsbar language` 手动切换。
- 只读查询 Pumpkin 官方性能接口，不修改世界或游戏逻辑；玩家离线、权限被撤销或插件卸载时只清理本插件创建的 BossBar。

## 命令

| 命令 | 权限 | 说明 |
| --- | --- | --- |
| `/tpsbar` | `tpsbar:command.toggle` | 开关自己的性能 BossBar |
| `/tpsbar empty=toggle` | `tpsbar:command.toggle` | 与 `/tpsbar` 相同，方便在客户端 Tab 补全中发现（显式使用时提示可直接省略） |
| `/tpsbar by mspt\|tps\|ping` | `tpsbar:command.toggle` | 切换个人血条进度指标（仅影响自己，不会自动开启已关闭的血条） |
| `/tpsbar language [code\|auto]` | `tpsbar:command.language` | 查看当前语言，或在 20 种语言中手动切换 / 恢复 `auto` 跟随客户端 |
| `/tpsbar help` | `tpsbar:command.help` | 查看当前权限下可用的命令与 MSPT 颜色说明 |
| `/tpsbar info` | `tpsbar:command.info` | 作者的一段诚实小说明 |

## 权限

| 节点 | 默认值 | 用途 |
| --- | --- | --- |
| `tpsbar:command` | `op level 3` | 总权限节点（通过权限插件授予时包含下方全部子节点） |
| `tpsbar:command.use` | `allow`（所有玩家） | 使用 `/tpsbar` 根命令与查看补全 |
| `tpsbar:command.toggle` | `op level 3` | 开关个人 TPSBar 及切换个人进度指标 |
| `tpsbar:command.language` | `allow`（所有玩家） | 查看或切换个人界面语言 |
| `tpsbar:command.help` | `allow`（所有玩家） | 查看 `/tpsbar help` |
| `tpsbar:command.info` | `allow`（所有玩家） | 查看 `/tpsbar info` |

Pumpkin 权限节点使用 `命名空间:节点` 格式（而非 Bukkit/Paper 的纯点号格式）。`config.toml` 中的 `permission.default_op_level`（范围 `0–4`）控制 `tpsbar:command.toggle` 与 `tpsbar:command` 的默认 OP 等级；设为 `0` 即对普通玩家开放性能条开关。

## 多语言（I18N）

TPSBar 内置 **20 种标准 IETF BCP 47 语言**：

`en` · `zh-Hans` · `zh-Hant` · `hi` · `es` · `fr` · `ar` · `bn` · `pt` · `ru` · `id` · `de` · `ja` · `tr` · `vi` · `ko` · `it` · `pl` · `uk` · `nl`

- **玩家界面**：默认处于 `auto` 模式，自动匹配 Java 与 Bedrock 客户端上报的语言；无法识别时回退到 `config.toml` 中的 `fallback_locale`（默认 `en`）。玩家可随时用 `/tpsbar language <代码>`（带 Tab 补全）固定个人语言，或用 `/tpsbar language auto` 恢复自动检测。
- **控制台与日志**：使用 `fallback_locale`（`en`、`zh-Hans`、`zh-Hant` 提供完整诊断翻译，其余语言回退至 `en`）。旧版配置或状态文件中的 `zh_cn`、`en_us` 仍可无缝识别。

## 配置与数据

首次加载会在 Pumpkin 分配给插件的私有数据目录生成 `config.toml`，未知配置项会记录告警并回退到默认值，避免拼写错误被静默忽略；所有配置项及默认值见 [`assets/config.default.toml`](assets/config.default.toml)。

- **MSPT 颜色区间（默认）**：`< 35 ms` 绿色 · `35–50 ms` 黄色 · `50–80 ms` 金色 · `≥ 80 ms` 红色。
- **血条进度满条值（默认）**：`mspt` 为 `50 ms`，`tps` 为目标 TPS（`20`），`ping` 为 `200 ms`。
- **状态持久化**：玩家开关、个人指标与语言偏好保存在插件私有目录的 `state.json`（schema 1），直接兼容 `v0.2`–`v0.4` 的已有数据并带有备份恢复机制。升级前建议先备份插件私有数据目录。

## 安装

通过 PPM 安装（在 Pumpkin 服务端目录运行）：

```powershell
ppm install 0Y9WQt4l
```

或者从 Release 下载 `tpsbar-v0.5+0.3.0.wasm`（可用 `SHA256SUMS.txt` 校验完整性），放入 Pumpkin 的 `plugins/` 目录后启动服务端。

首次加载或替换 `.wasm` 文件后（Pumpkin 按文件 SHA-256 记录授权），请在服务端控制台按提示批准插件所需的两个私有数据目录权限：

- `fs.read.data`
- `fs.write.data`

## 兼容性

| Pumpkin 版本 | 推荐 TPSBar 版本 | 目标 / API | 说明 |
| --- | --- | --- | --- |
| **Pumpkin `0.3.0+`**（已实测 `0.3.0` 与 `0.3.1`） | **`v0.5+0.3.0`** | WASIp3 / `pumpkin:plugin@0.2.0` | 通用构建，兼容 `0.3.x` 系列服务端 |
| **Pumpkin `0.2.1`–`0.2.2`**（旧版） | **[`v0.3+0.2.1`](https://github.com/PingGai/Pumpkin-TPSBar/releases/tag/v0.3%2B0.2.1)** | WASIp2 / `pumpkin:plugin@0.1.0` | 历史版本线 |

- **Java 客户端**：支持标题分段彩色显示，重生与跨维度切换后自动恢复 BossBar。
- **Bedrock 客户端**：Pumpkin 当前会将 BossBar 标题转为纯文本（数值与血条本身颜色仍正常显示），跨维度切换后自动重新挂载。
- **TPS 数值**：基于 Pumpkin 最近约 100 tick 平均 MSPT 计算，并按 `target_tps`（默认 20）封顶。

## 构建

需要 Rust `1.100.1`（由 `rust-toolchain.toml` 固定）与 `wasm32-wasip3` 目标；Plugin API 固定在 Pumpkin `0.3.0+26.4-26.70` 提交 `6f6321a824462476d958f854b29c11bf005e6993`：

```powershell
rustup target add wasm32-wasip3
rustup run 1.100.1 cargo fmt --all -- --check
rustup run 1.100.1 cargo test --locked --target x86_64-pc-windows-msvc
rustup run 1.100.1 cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
rustup run 1.100.1 cargo clippy --locked --target wasm32-wasip3 --all-targets -- -D warnings
rustup run 1.100.1 cargo build --locked --release
```

`.cargo/config.toml` 已将默认目标设为 `wasm32-wasip3`，原始构建产物位于 `target/wasm32-wasip3/release/tpsbar.wasm`；发布线版本由 `build/version.txt`（当前 `0.5`）统一管理。

- **开发快照**：运行 `.\build\build.ps1`，在 `publish/` 生成带 UTC 时间戳的 `.wasm` 与包含完整许可证的 `.zip`。
- **正式发布包**：运行 `.\build\build.ps1 -Release -OutputDirectory <out-dir>` 生成已去除本机路径的 `tpsbar-v0.5+0.3.0.wasm` 与 `.zip`，再运行 `.\build\verify.ps1 -ArtifactDirectory <out-dir> -ExpectedVersion v0.5+0.3.0` 完成校验并输出 `SHA256SUMS.txt`。

## 关于与许可证

TPSBar 是 PING 出于个人兴趣发起并监督的开源自用插件，**代码由 LLM 编写**。它是一个只读性能显示工具，不包含任何恶意行为，仅请求插件私有数据目录权限（`fs.read.data`、`fs.write.data`），不联网也不修改世界数据。本软件依据 [Apache License 2.0](LICENSE) 按“现状”（"AS IS"）提供，不附带任何担保或长期维护承诺，且与 PumpkinMC 官方组织及 Mojang AB 无任何隶属关系。

Copyright 2025-2026 PING · 第三方依赖摘要见 [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)，许可证正文归档在 `LICENSES/`。更新 `Cargo.lock` 后运行 `./scripts/update-licenses.ps1` 同步许可证归档。
