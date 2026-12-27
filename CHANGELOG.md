# 更新记录

## v0.5+0.3.0 - 2026-12-27

- feat(compat): 基于 Pumpkin `0.3.0+26.4-26.70`（`pumpkin:plugin@0.2.0`、WASIp3）构建通用版本，同时兼容 Pumpkin `0.3.0` 与 `0.3.1+` / Build against Pumpkin `0.3.0+26.4-26.70` (`pumpkin:plugin@0.2.0`, WASIp3) as one universal binary compatible with both Pumpkin `0.3.0` and `0.3.1+`.
- feat(i18n): 内置 20 种标准 IETF BCP 47 语言并自动识别 Java/Bedrock 客户端语言，新增 `/tpsbar language [code|auto]` 个人语言切换与 Tab 补全 / Add 20 standard IETF BCP 47 languages with automatic Java/Bedrock client detection and `/tpsbar language [code|auto]` with tab completion.
- feat(commands): 新增按权限动态显示的 `/tpsbar help`（含 MSPT 颜色图例）和逐句节奏输出的 `/tpsbar info` 作者说明，并改用干净的错误提示格式 / Add permission-aware `/tpsbar help` with an MSPT color legend, paced `/tpsbar info` author note, and cleaner command error output.
- feat(permissions): 细化权限树：`tpsbar:command.use`、`help`、`info`、`language` 默认对所有玩家开放，`tpsbar:command.toggle` 维持默认 OP 3，并新增总权限节点 `tpsbar:command` / Split permissions into `tpsbar:command.use`, `help`, `info`, and `language` (allow by default), keep `tpsbar:command.toggle` at OP 3, and add the `tpsbar:command` umbrella node.
- refactor(config): 按 Pumpkin 官方风格重写默认配置文件，默认回退语言改为 `en`（仍兼容旧版 `zh_cn`/`en_us`），未知配置项会告警回退，并为状态保存补齐大小保护 / Adopt Pumpkin-style config formatting with `en` as default fallback locale (preserving legacy `zh_cn`/`en_us` compatibility), warn on unknown config keys, and guard state saves against oversized files.
- build(release): 精简依赖并启用路径重映射去除构建机本地路径，拆分重构运行时模块 / Trim dependencies, strip local host paths from release WASM builds via path remapping, and split runtime modules.
- docs(repo): 清理冗余截图与遗留元数据文件，精简双语 README、`NOTICE` 及自动发布说明模板 / Remove unused screenshots and legacy metadata files, and streamline the bilingual READMEs, `NOTICE`, and release notes template.

## v0.4+0.3.1 - 2026-12-27

- feat(compat): 适配 Pumpkin `0.3.1+26.4.1-26.70`（`pumpkin:plugin@0.2.1` 异步 WIT 与 `wasm32-wasip3`），更新生命周期、命令、事件、定时任务与 BossBar 异步调用，并将发布线升至 `0.4`、工具链升至 Rust `1.100.1` / Adapt to Pumpkin `0.3.1+26.4.1-26.70` (`pumpkin:plugin@0.2.1` async WIT and `wasm32-wasip3`), bump the release line to `0.4`, and upgrade the toolchain to Rust `1.100.1`.
- fix(runtime): 按玩家 UUID 串行化 BossBar 异步变更并合并并发操作，消除颜色缓存失步与创建竞态；增加跨维度重生丢包宽限窗口、按 `entity_id` 校验离线清理、直接调用 `remove_player` 处理终末之诗场景，并在重生与切换世界后延迟重建 BossBar 兼容 Java 与 Bedrock 客户端 / Serialize per-player BossBar async mutations with coalescing to prevent color/create races, add a consecutive-miss grace window and `entity_id`-checked leave cleanup, remove bars directly via `remove_player` when a player handle is available, and reattach bars after respawns and world changes for Java and Bedrock clients.
- perf(runtime): 缓存已发送的标题渲染键、进度与颜色，未变化时跳过标题构建与宿主发包；优化 `i18n` 零分配语言簇解析与无占位符快速路径，并移除未使用的 `toml_writer` 依赖特性 / Deduplicate unchanged BossBar title, health, and color updates, add zero-allocation locale parsing and fast-path lookups in `i18n`, and drop the unused `toml_writer` feature.
- fix(commands): 为 `/tpsbar` 与 `/tpsbar by` 补充未初始化与卸载中保护，跳过无变化的个人指标写盘，并复用已校验权限避免重复宿主调用 / Guard command handlers when uninitialized or shutting down, skip no-op disk writes for unchanged personal metrics, and avoid redundant permission roundtrips.
- fix(state): 为配置与状态文件读取增加 `1 MiB` 上限，修复备份轮换窗口与临时文件残留，支持自动规范化大写或带连字符的 UUID 键，并跟踪脏标记跳过无变更卸载写盘 / Bound config and state reads to `1 MiB`, harden backup rotation and temp-file cleanup, normalize uppercase/hyphenated UUID keys on load, and skip clean shutdown writes via dirty tracking.
- fix(config): 校验 `fallback_locale` 与 `thresholds.tps.yellow_below <= target_tps`，在校验回退时保留受支持的 `fallback_locale`，修复默认配置写入失败残留与 `i18n` 未闭合 `{` 占位符解析，并清洗负零与非有限 MSPT 显示值 / Validate `fallback_locale` and `thresholds.tps.yellow_below <= target_tps`, retain supported `fallback_locale` across validation fallbacks, fix unclosed `{` placeholder parsing, and sanitize negative/non-finite MSPT display values.
- ci(release): 升级 CI/CD 至 Node 24 Actions，补齐主机与 WASM 目标严格 Clippy、跨平台 `build.ps1`/`verify.ps1` 校验、`SHA256SUMS.txt` 与基于标签的双语自动 Release 发布，并改进第三方许可证非破坏性更新脚本 / Upgrade CI/CD to Node 24 actions with strict host and WASM Clippy, cross-platform build/verify scripts, `SHA256SUMS.txt`, tag-driven bilingual releases, and non-destructive license regeneration.
- docs(legal): 更新中英文 README、`NOTICE` 与 `ASSETS_LICENSES.md`，补充 Pumpkin `0.3.1` 兼容说明、个人兴趣/非恶意/按现状免责声明及完整截图归属说明 / Update bilingual READMEs, `NOTICE`, and `ASSETS_LICENSES.md` with Pumpkin `0.3.1` compatibility notes, personal/non-malicious/AS-IS disclaimers, and full screenshot attribution.

## v0.3+0.2.1 - 2026-10-31

- feat(commands): 新增带补全的 `/tpsbar empty=toggle`，与空参数共用个人开关；仅显式使用子命令时提示可以省略参数 / Add a suggested explicit toggle command and show the shorter-form tip only when the subcommand is used.
- fix(preferences): `/tpsbar by mspt|tps|ping` 改为独立保存每名玩家的选择，兼容 0.2 开关数据 / Save personal progress metrics across restarts while preserving 0.2 toggle data.
- refactor(i18n): 语言目录分为玩家消息 `player` 和后台诊断 `diagnostic`，保存错误详情仅进入日志 / Separate player text from diagnostics and keep storage details in logs.
- fix(state): 修复损坏主文件覆盖有效备份的问题，先同步临时备份再替换；恢复备份轮换中断留下的副本，没有可用副本时停止加载或保存并保留原文件 / Preserve valid backups, recover interrupted backup rotation, and stop loading or saving when no usable state copy remains.
- build(version): 插件内部显示带时间戳与 Pumpkin 版本的开发版本号 / Include the development timestamp and Pumpkin version in plugin metadata.

## v0.2+0.2.1 - 2026-10-28

- feat: 适配 Pumpkin 0.2.1 的插件生命周期与新版 SDK builder API，保留玩家独立开关、指标刷新和卸载清理。
- chore: 锁定 Pumpkin `0.2.1` Plugin API（`224f9f8144ca53a8d0800acb87607d714196e2a6`），将 Rust 工具链与 CI 升至 `1.97.1`。
- chore: 将正式产物命名为 `tpsbar-v0.2+0.2.1.wasm`，开发快照附带完整时间戳版本和 Pumpkin semver。
- docs: 双语 README 新增 PPM 安装命令 `ppm install 0Y9WQt4l`，更新 Pumpkin 兼容性和项目署名。

## v0.1+0.1.0-dev - 2026-08-21

- feat: 新增按玩家独立启用并持久化的 TPS BossBar。
- feat: 新增 TPS、MSPT、Ping 彩色数值显示。
- feat: 新增 `/tpsbar` 切换命令和 `tpsbar:command.toggle` 权限节点。
- feat: 新增刷新周期、目标 TPS、权限等级和颜色阈值配置。
- feat: 新增 BossBar 进度指标配置：默认按 MSPT 填充，50 MSPT 达到满条，并支持 `/tpsbar by mspt|tps|ping` 运行时切换。
- chore: 固定 Rust 1.95 构建工具链，避免旧版 `wasm-component-ld` 触发 Pumpkin WIT 组件化错误。
- feat: 新增简体中文与英文消息。
- docs: 新增默认简体中文、可互相跳转的中英双语 README 与市场发布文案。
- chore: 新增 Apache-2.0 主许可证和可重复生成的第三方许可证归档流程。
- chore: GitHub Actions 为 WASM 构建产物自动追加发布线版本号，并在 push、Pull Request、手动触发和 tag 构建中保持一致的命名规则。
- docs: README 安装说明改用带版本号的 `tpsbar-v0.1.wasm`，同时保留 Cargo 原始构建路径说明。
- chore: 将 v0.1 Release 的下载资产命名为 `tpsbar-v0.1.wasm`。
