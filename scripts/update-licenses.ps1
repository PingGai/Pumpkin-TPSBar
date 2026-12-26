[CmdletBinding()]
param(
    [string]$PumpkinRepoPath
)

$ErrorActionPreference = 'Stop'
$OutputEncoding = [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()

function Read-WitLicenseFromGit {
    param(
        [Parameter(Mandatory = $true)]
        [string]$RepoPath,
        [Parameter(Mandatory = $true)]
        [string]$Commit
    )

    if (-not (Test-Path -LiteralPath $RepoPath -PathType Container)) {
        return $null
    }
    $repoForGit = ([IO.Path]::GetFullPath($RepoPath)).Replace('\', '/')
    $objectSpec = "${Commit}:crates/pumpkin-plugin-wit/LICENSE-APACHE"
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $lines = & git -c "safe.directory=$repoForGit" -C $RepoPath show $objectSpec 2>$null
        $exitCode = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousPreference
    }
    if ($exitCode -ne 0 -or -not $lines) {
        return $null
    }
    $lineFeed = [string][char]10
    return (($lines -join $lineFeed).TrimEnd() + $lineFeed)
}

function Read-WitLicenseFromCheckout {
    param(
        [Parameter(Mandatory = $true)]
        [string]$CheckoutPath,
        [Parameter(Mandatory = $true)]
        [string]$Commit
    )

    $licensePath = Join-Path $CheckoutPath 'crates/pumpkin-plugin-wit/LICENSE-APACHE'
    if (-not (Test-Path -LiteralPath $licensePath -PathType Leaf)) {
        return $null
    }
    $repoForGit = ([IO.Path]::GetFullPath($CheckoutPath)).Replace('\', '/')
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $head = (& git -c "safe.directory=$repoForGit" -C $CheckoutPath rev-parse HEAD 2>$null)
        $exitCode = $LASTEXITCODE
    }
    finally {
        $ErrorActionPreference = $previousPreference
    }
    if ($exitCode -ne 0 -or ([string]$head).Trim() -ne $Commit) {
        return $null
    }
    $lineFeed = [string][char]10
    $raw = [IO.File]::ReadAllText($licensePath, [Text.Encoding]::UTF8)
    $normalized = ($raw -replace "`r`n", $lineFeed -replace "`r", $lineFeed).TrimEnd() + $lineFeed
    return $normalized
}

$projectRoot = [IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$licensesDirectory = [IO.Path]::GetFullPath((Join-Path $projectRoot 'LICENSES'))
$projectPrefix = $projectRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
$toolchainPath = Join-Path $projectRoot 'rust-toolchain.toml'
$toolchainConfiguration = [IO.File]::ReadAllText($toolchainPath, [Text.Encoding]::UTF8)
$toolchainMatch = [regex]::Match($toolchainConfiguration, '(?m)^channel\s*=\s*"(?<channel>[^"]+)"')
if (-not $toolchainMatch.Success) {
    throw 'rust-toolchain.toml 中未找到 channel。'
}
$toolchain = $toolchainMatch.Groups['channel'].Value

$targetMatch = [regex]::Match($toolchainConfiguration, '(?m)^targets\s*=\s*\[\s*"(?<target>[^"]+)"')
$wasmTarget = if ($targetMatch.Success) { $targetMatch.Groups['target'].Value } else { 'wasm32-wasip3' }

if (-not $licensesDirectory.StartsWith($projectPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw "拒绝操作项目目录之外的许可证目录：$licensesDirectory"
}

if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) {
    throw '未找到 cargo-about。请先执行：cargo install --locked cargo-about'
}

$aboutConfig = Join-Path $projectRoot 'about.toml'
$summaryTemplate = Join-Path $projectRoot 'build/third_party.hbs'
$licensesTemplate = Join-Path $projectRoot 'build/licenses.hbs'
$licensesConfigPath = Join-Path $projectRoot 'licenses.config.json'
$summaryOutput = Join-Path $projectRoot 'THIRD-PARTY-NOTICES.md'

$lockPath = Join-Path $projectRoot 'Cargo.lock'
$lockContent = [IO.File]::ReadAllText($lockPath, [Text.Encoding]::UTF8)
$pumpkinApiMatch = [regex]::Match(
    $lockContent,
    '(?m)^\[\[package\]\]\r?\nname = "pumpkin-plugin-api"\r?\nversion = "(?<version>[^"]+)"\r?\nsource = "git\+https://github\.com/Pumpkin-MC/Pumpkin\.git\?rev=(?<revision>[0-9a-f]{40})#(?<commit>[0-9a-f]{40})"'
)
if (-not $pumpkinApiMatch.Success) {
    throw 'Cargo.lock 中未找到固定 revision 的 pumpkin-plugin-api。'
}

$pumpkinVersion = $pumpkinApiMatch.Groups['version'].Value
$pumpkinCommit = $pumpkinApiMatch.Groups['commit'].Value
$expectedWitLabel = "Pumpkin $pumpkinVersion"

$summaryTemplateText = [IO.File]::ReadAllText($summaryTemplate, [Text.Encoding]::UTF8)
if ($summaryTemplateText.IndexOf($expectedWitLabel, [StringComparison]::Ordinal) -lt 0) {
    throw "build/third_party.hbs 未包含与 Cargo.lock 一致的 Pumpkin 版本标识：$expectedWitLabel"
}
$licensesConfigText = [IO.File]::ReadAllText($licensesConfigPath, [Text.Encoding]::UTF8)
if ($licensesConfigText.IndexOf($expectedWitLabel, [StringComparison]::Ordinal) -lt 0) {
    throw "licenses.config.json 未包含与 Cargo.lock 一致的 Pumpkin 版本标识：$expectedWitLabel"
}

$witLicenseText = $null
if (-not [string]::IsNullOrWhiteSpace($PumpkinRepoPath)) {
    $resolvedRepo = if ([IO.Path]::IsPathRooted($PumpkinRepoPath)) {
        [IO.Path]::GetFullPath($PumpkinRepoPath)
    } else {
        [IO.Path]::GetFullPath((Join-Path (Get-Location).Path $PumpkinRepoPath))
    }
    if (-not (Test-Path -LiteralPath $resolvedRepo -PathType Container)) {
        throw "指定的 Pumpkin 源码仓库不存在：$resolvedRepo"
    }
    $witLicenseText = Read-WitLicenseFromGit -RepoPath $resolvedRepo -Commit $pumpkinCommit
    if (-not $witLicenseText) {
        $witLicenseText = Read-WitLicenseFromCheckout -CheckoutPath $resolvedRepo -Commit $pumpkinCommit
    }
    if (-not $witLicenseText) {
        throw "无法从指定的 Pumpkin 源码仓库读取提交 $pumpkinCommit 的 WIT 许可证：$resolvedRepo"
    }
} else {
    $siblingSource = [IO.Path]::GetFullPath((Join-Path $projectRoot '../SOURCE/Pumpkin'))
    $witLicenseText = Read-WitLicenseFromGit -RepoPath $siblingSource -Commit $pumpkinCommit

    if (-not $witLicenseText) {
        $cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
            $env:CARGO_HOME
        } else {
            Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo'
        }

        $gitDbRoot = Join-Path $cargoHome 'git/db'
        if (Test-Path -LiteralPath $gitDbRoot -PathType Container) {
            foreach ($dbDir in Get-ChildItem -LiteralPath $gitDbRoot -Directory -Filter 'pumpkin-*') {
                $witLicenseText = Read-WitLicenseFromGit -RepoPath $dbDir.FullName -Commit $pumpkinCommit
                if ($witLicenseText) { break }
            }
        }

        if (-not $witLicenseText) {
            $checkoutsRoot = Join-Path $cargoHome 'git/checkouts'
            if (Test-Path -LiteralPath $checkoutsRoot -PathType Container) {
                foreach ($repoGroup in Get-ChildItem -LiteralPath $checkoutsRoot -Directory -Filter 'pumpkin-*') {
                    foreach ($checkoutDir in Get-ChildItem -LiteralPath $repoGroup.FullName -Directory) {
                        $witLicenseText = Read-WitLicenseFromCheckout -CheckoutPath $checkoutDir.FullName -Commit $pumpkinCommit
                        if ($witLicenseText) { break }
                    }
                    if ($witLicenseText) { break }
                }
            }
        }
    }

    if (-not $witLicenseText) {
        throw "无法在 ../SOURCE/Pumpkin 或 Cargo git 缓存中找到提交 $pumpkinCommit 的 crates/pumpkin-plugin-wit/LICENSE-APACHE。请通过 -PumpkinRepoPath 指定 Pumpkin 仓库路径。"
    }
}

$stagingRoot = Join-Path ([IO.Path]::GetTempPath()) ("tpsbar-licenses-stage-{0}" -f [guid]::NewGuid())
$stagedSummary = Join-Path $stagingRoot 'THIRD-PARTY-NOTICES.md'
$stagedLicensesRaw = Join-Path $stagingRoot 'licenses-raw.txt'
$stagedLicensesDirectory = Join-Path $stagingRoot 'LICENSES'
$backupDirectory = Join-Path $projectRoot (".licenses-backup-{0}" -f [guid]::NewGuid())

[IO.Directory]::CreateDirectory($stagedLicensesDirectory) | Out-Null

Push-Location -LiteralPath $projectRoot
try {
    & rustup run $toolchain cargo about generate --locked --target $wasmTarget --config $aboutConfig --output-file $stagedSummary $summaryTemplate
    if ($LASTEXITCODE -ne 0) { throw "cargo-about 汇总生成失败，退出代码：$LASTEXITCODE" }
    & rustup run $toolchain cargo about generate --locked --target $wasmTarget --config $aboutConfig --output-file $stagedLicensesRaw $licensesTemplate
    if ($LASTEXITCODE -ne 0) { throw "cargo-about 许可证正文生成失败，退出代码：$LASTEXITCODE" }

    $currentLicenseId = $null
    $buffer = [Collections.Generic.List[string]]::new()
    $lineFeed = [string][char]10
    foreach ($line in Get-Content -LiteralPath $stagedLicensesRaw -Encoding UTF8) {
        if ($line -match '^---BEGIN LICENSE (.+)---$') {
            $currentLicenseId = $Matches[1]
            $buffer.Clear()
            continue
        }
        if ($line -match '^---END LICENSE (.+)---$') {
            if ($currentLicenseId) {
                $safeId = $currentLicenseId -replace '[^A-Za-z0-9._+-]', '_'
                $licensePath = Join-Path $stagedLicensesDirectory ("$safeId.txt")
                $text = ($buffer -join $lineFeed).TrimEnd() + $lineFeed
                [IO.File]::WriteAllText($licensePath, $text, [Text.UTF8Encoding]::new($false))
            }
            $currentLicenseId = $null
            $buffer.Clear()
            continue
        }
        if ($currentLicenseId) {
            [void]$buffer.Add($line)
        }
    }

    # pumpkin-plugin-wit 是绑定生成输入而不是独立 Cargo 包，cargo-about 不会枚举它。
    # 许可证正文从 Cargo.lock 固定的 Pumpkin revision 读取。
    $witLicense = Join-Path $stagedLicensesDirectory 'Pumpkin-plugin-WIT-Apache-2.0.txt'
    [IO.File]::WriteAllText($witLicense, $witLicenseText, [Text.UTF8Encoding]::new($false))

    $stagedFiles = @(Get-ChildItem -LiteralPath $stagedLicensesDirectory -File)
    if ($stagedFiles.Count -lt 2) {
        throw "暂存许可证目录文件数量异常：$($stagedFiles.Count)"
    }
    if (-not (Test-Path -LiteralPath $stagedSummary -PathType Leaf) -or (Get-Item -LiteralPath $stagedSummary).Length -eq 0) {
        throw '生成的 THIRD-PARTY-NOTICES.md 为空。'
    }

    # 先将旧 LICENSES/ 移作临时备份再写入新文件，避免生成或替换失败破坏仓库现有许可证目录。
    $hadExistingLicenses = Test-Path -LiteralPath $licensesDirectory -PathType Container
    if ($hadExistingLicenses) {
        [IO.Directory]::Move($licensesDirectory, $backupDirectory)
    }
    try {
        [IO.Directory]::CreateDirectory($licensesDirectory) | Out-Null
        foreach ($file in $stagedFiles) {
            $destination = Join-Path $licensesDirectory $file.Name
            [IO.File]::Copy($file.FullName, $destination, $true)
        }
        [IO.File]::Copy($stagedSummary, $summaryOutput, $true)
    }
    catch {
        if (Test-Path -LiteralPath $licensesDirectory -PathType Container) {
            Remove-Item -LiteralPath $licensesDirectory -Recurse -Force
        }
        if ($hadExistingLicenses -and (Test-Path -LiteralPath $backupDirectory -PathType Container)) {
            [IO.Directory]::Move($backupDirectory, $licensesDirectory)
        }
        throw
    }

    if (Test-Path -LiteralPath $backupDirectory -PathType Container) {
        Remove-Item -LiteralPath $backupDirectory -Recurse -Force
    }
}
finally {
    Pop-Location
    if (Test-Path -LiteralPath $stagingRoot) {
        Remove-Item -LiteralPath $stagingRoot -Recurse -Force
    }
}

Write-Host '第三方许可证已更新。'
