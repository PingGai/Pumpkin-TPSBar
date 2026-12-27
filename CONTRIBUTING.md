# 贡献与提交规范 / Contributing

从本规范加入仓库起，新提交采用 Conventional Commits，中文在前，英文在后。历史提交和已发布的 CHANGELOG 不追溯改写。

```text
<type>(<scope>): 中文描述 / English description
```

按改动目的选择 `feat`（功能）、`fix`（修复）、`refactor`（整理代码）、`perf`（性能）、`test`（测试）、`docs`（文档）、`build`（构建）、`ci`（自动检查）或 `chore`（维护）。scope 可省略。描述用日常语言说明改动；互不相关的类型分开提交。

```text
fix(commands): 让每名玩家单独保存进度指标 / Save the progress metric for each player
docs(readme): 补充个人指标设置说明 / Explain personal metric settings
```

New commits use Conventional Commits with Chinese first and English second, separated by ` / `. Choose a type that describes the change, keep unrelated purposes in separate commits, and use plain language. Existing commits and released changelog entries are preserved.

提交前运行 / Before committing:

```powershell
rustup run 1.100.1 cargo fmt --all -- --check
rustup run 1.100.1 cargo test --locked --target x86_64-pc-windows-msvc
rustup run 1.100.1 cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
rustup run 1.100.1 cargo clippy --locked --target wasm32-wasip3 --all-targets -- -D warnings
.\build\verify.ps1 -SkipArtifacts
```

Linux 使用 `x86_64-unknown-linux-gnu` 主机目标。更新 `Cargo.lock` 后先运行 `.\scripts\update-licenses.ps1` 同步第三方许可证归档；普通开发构建运行 `.\build\build.ps1`（输出至 `publish/`），正式发布构建运行 `.\build\build.ps1 -Release -OutputDirectory <out-dir>` 并使用 `.\build\verify.ps1 -ArtifactDirectory <out-dir>` 校验产物与 `SHA256SUMS.txt`。

On Linux, use the `x86_64-unknown-linux-gnu` host target. After updating `Cargo.lock`, run `.\scripts\update-licenses.ps1` to refresh third-party license notices. Run `.\build\build.ps1` for a timestamped development build (in `publish/`), or `.\build\build.ps1 -Release -OutputDirectory <out-dir>` followed by `.\build\verify.ps1 -ArtifactDirectory <out-dir>` for release builds and `SHA256SUMS.txt` verification.
