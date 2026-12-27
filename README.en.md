# TPSBar

[简体中文](README.md) | [English](README.en.md)

TPSBar is a lightweight Rust/WASM performance BossBar plugin for Pumpkin servers. Players can independently toggle their own performance bar, pick their progress metric, and choose from 20 languages; all preferences persist across reconnects and server restarts. The layout is inspired by Purpur's TPSBar.

![TPSBar preview](assets/screenshots/tpsbar-example.png)

```text
TPS: 20.00  MSPT: 19.24 ms  PING: 8 ms
```

## Features

- Off by default and shown only to players who toggle it on; per-player visibility, progress metric, and language preferences are persisted independently.
- Color-coded TPS, MSPT, and Ping readouts; the BossBar color reflects server MSPT health while bar progress tracks each player's chosen metric (`mspt`, `tps`, or `ping`).
- Built-in support for 20 standard IETF BCP 47 languages with automatic Java/Bedrock client locale detection and per-player switching via `/tpsbar language`.
- Read-only queries against official Pumpkin server metrics — never touches worlds or gameplay logic, and cleanly removes only its own BossBars on disconnect, permission loss, or unload.

## Commands

| Command | Permission | Description |
| --- | --- | --- |
| `/tpsbar` | `tpsbar:command.toggle` | Toggle your performance BossBar |
| `/tpsbar empty=toggle` | `tpsbar:command.toggle` | Same as `/tpsbar` for tab-completion discovery (shows a short-form hint when used explicitly) |
| `/tpsbar by mspt\|tps\|ping` | `tpsbar:command.toggle` | Pick your personal bar progress metric (does not affect others or enable a hidden bar) |
| `/tpsbar language [code\|auto]` | `tpsbar:command.language` | View your current language, switch among 20 languages, or reset to `auto` (follow client) |
| `/tpsbar help` | `tpsbar:command.help` | Show available commands and the MSPT color legend (filtered by permission) |
| `/tpsbar info` | `tpsbar:command.info` | A short, honest note from the author |

## Permissions

| Node | Default | Purpose |
| --- | --- | --- |
| `tpsbar:command` | `op level 3` | Umbrella node granting all TPSBar sub-permissions when assigned via a permission plugin |
| `tpsbar:command.use` | `allow` (everyone) | Access and tab-complete the root `/tpsbar` command |
| `tpsbar:command.toggle` | `op level 3` | Toggle your TPSBar and change your personal progress metric |
| `tpsbar:command.language` | `allow` (everyone) | View or change your personal UI language |
| `tpsbar:command.help` | `allow` (everyone) | Run `/tpsbar help` |
| `tpsbar:command.info` | `allow` (everyone) | Run `/tpsbar info` |

Pumpkin uses `namespace:node` permission strings (not Bukkit/Paper dot-only names). `permission.default_op_level` in `config.toml` (`0–4`) controls the default OP level for `tpsbar:command.toggle` and `tpsbar:command`; set it to `0` to let regular players toggle their own bar by default.

## Languages (I18N)

TPSBar ships with **20 standard IETF BCP 47 languages**:

`en` · `zh-Hans` · `zh-Hant` · `hi` · `es` · `fr` · `ar` · `bn` · `pt` · `ru` · `id` · `de` · `ja` · `tr` · `vi` · `ko` · `it` · `pl` · `uk` · `nl`

- **Player UI**: Defaults to `auto`, matching each player's Java or Bedrock client locale and falling back to `fallback_locale` (`en` by default) when unrecognized. Players can pin a language anytime with `/tpsbar language <code>` (with tab completion) or return to automatic detection with `/tpsbar language auto`.
- **Console & diagnostics**: Uses `fallback_locale` (full diagnostic translations in `en`, `zh-Hans`, and `zh-Hant`; other locales fall back to `en`). Legacy tags such as `zh_cn` and `en_us` in existing configs or state files continue to work seamlessly.

## Configuration and data

On first load, TPSBar writes `config.toml` to the private plugin data directory assigned by Pumpkin; unknown keys log a warning and fall back to defaults so typos don't fail silently. See [`assets/config.default.toml`](assets/config.default.toml) for all options and defaults.

- **Default MSPT color bands**: `< 35 ms` green · `35–50 ms` yellow · `50–80 ms` gold · `≥ 80 ms` red.
- **Default full-bar thresholds**: `mspt` fills at `50 ms`, `tps` at `target_tps` (`20`), and `ping` at `200 ms`.
- **Persistence**: Toggle states, personal metrics, and language overrides live in `state.json` (schema 1) inside the private plugin data directory, directly compatible with `v0.2`–`v0.4` data with automatic backup recovery. Back up the plugin data directory before upgrading.

## Installation

Install with PPM from your Pumpkin server directory:

```powershell
ppm install 0Y9WQt4l
```

Or download `tpsbar-v0.5+0.3.0.wasm` from Releases (verify with `SHA256SUMS.txt`), drop it into Pumpkin's `plugins/` folder, and start the server.

On first load (and whenever the `.wasm` file changes, since Pumpkin keys approvals by SHA-256), approve the plugin's two private data-directory permissions in the server console:

- `fs.read.data`
- `fs.write.data`

## Compatibility

| Pumpkin Version | Recommended TPSBar | Target / API | Notes |
| --- | --- | --- | --- |
| **Pumpkin `0.3.0+`** (verified on `0.3.0` & `0.3.1`) | **`v0.5+0.3.0`** | WASIp3 / `pumpkin:plugin@0.2.0` | Universal build for `0.3.x` servers |
| **Pumpkin `0.2.1`–`0.2.2`** (legacy) | **[`v0.3+0.2.1`](https://github.com/PingGai/Pumpkin-TPSBar/releases/tag/v0.3%2B0.2.1)** | WASIp2 / `pumpkin:plugin@0.1.0` | Legacy release line |

- **Java clients**: Full segmented rich-text title colors, with automatic BossBar reattachment after respawns and dimension changes.
- **Bedrock clients**: Pumpkin currently flattens BossBar titles to plain text (numeric values and bar color still work), with automatic reattachment after dimension changes.
- **TPS readout**: Derived from Pumpkin's recent ~100-tick average MSPT and capped at `target_tps` (`20` by default).

## Building

Requires Rust `1.100.1` (pinned in `rust-toolchain.toml`) and the `wasm32-wasip3` target. The Plugin API is pinned to Pumpkin `0.3.0+26.4-26.70` at commit `6f6321a824462476d958f854b29c11bf005e6993`:

```powershell
rustup target add wasm32-wasip3
rustup run 1.100.1 cargo fmt --all -- --check
rustup run 1.100.1 cargo test --locked --target x86_64-pc-windows-msvc
rustup run 1.100.1 cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
rustup run 1.100.1 cargo clippy --locked --target wasm32-wasip3 --all-targets -- -D warnings
rustup run 1.100.1 cargo build --locked --release
```

`.cargo/config.toml` sets `wasm32-wasip3` as the default target (raw Cargo output: `target/wasm32-wasip3/release/tpsbar.wasm`), and `build/version.txt` (`0.5`) is the single source of truth for the release line.

- **Dev snapshot**: Run `.\build\build.ps1` to write a UTC-timestamped `.wasm` and full-license `.zip` to `publish/`.
- **Release bundle**: Run `.\build\build.ps1 -Release -OutputDirectory <out-dir>` to build `tpsbar-v0.5+0.3.0.wasm` (with local host paths stripped) and `.zip`, then run `.\build\verify.ps1 -ArtifactDirectory <out-dir> -ExpectedVersion v0.5+0.3.0` to verify the bundle and generate `SHA256SUMS.txt`.

## About and license

TPSBar is a personal hobby plugin designed and supervised by PING, with **its code written by LLMs**. It is a read-only, non-malicious HUD that requests only its private data-directory permissions (`fs.read.data` and `fs.write.data`), makes no network calls, and never modifies worlds. Provided "AS IS" under the [Apache License 2.0](LICENSE) without warranty or maintenance guarantees, and unaffiliated with PumpkinMC or Mojang AB.

Copyright 2025-2026 PING · See [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) and `LICENSES/` for third-party attributions. After updating `Cargo.lock`, run `./scripts/update-licenses.ps1` to refresh license archives.
