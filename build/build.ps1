[CmdletBinding()]
param(
    [switch]$Release,
    [string]$OutputDirectory
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Get-RemapPathPrefixes {
    param(
        [Parameter(Mandatory)]
        [string]$SourcePath,
        [Parameter(Mandatory)]
        [string]$TargetPrefix
    )

    if ([string]::IsNullOrWhiteSpace($SourcePath)) {
        return @()
    }
    $normalized = [IO.Path]::GetFullPath($SourcePath).TrimEnd('\', '/')
    if ([string]::IsNullOrEmpty($normalized)) {
        return @()
    }

    $candidates = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    [void]$candidates.Add($normalized)
    if ($normalized -match '^[A-Za-z]:') {
        $drive = $normalized.Substring(0, 1)
        $rest = $normalized.Substring(1)
        [void]$candidates.Add($drive.ToUpperInvariant() + $rest)
        [void]$candidates.Add($drive.ToLowerInvariant() + $rest)
    }
    foreach ($slashVariant in @($candidates | ForEach-Object { $_.Replace('\', '/') })) {
        [void]$candidates.Add($slashVariant)
    }

    $result = [Collections.Generic.List[string]]::new()
    foreach ($prefix in $candidates) {
        [void]$result.Add("--remap-path-prefix=$prefix=$TargetPrefix")
    }
    return $result.ToArray()
}

$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$versionPath = Join-Path $projectRoot 'build/version.txt'
$manifestPath = Join-Path $projectRoot 'Cargo.toml'
$toolchainPath = Join-Path $projectRoot 'rust-toolchain.toml'
$releaseLine = ([IO.File]::ReadAllText($versionPath, [Text.Encoding]::UTF8)).Trim()

if ($releaseLine -notmatch '^\d+\.\d+$') {
    throw "无效发布线版本：$releaseLine（build/version.txt 只能写 major.minor）"
}

$toolchainConfiguration = [IO.File]::ReadAllText($toolchainPath, [Text.Encoding]::UTF8)
$toolchainMatch = [regex]::Match($toolchainConfiguration, '(?m)^channel\s*=\s*"(?<channel>[^"]+)"')
if (-not $toolchainMatch.Success) {
    throw 'rust-toolchain.toml 中未找到 channel。'
}
$toolchain = $toolchainMatch.Groups['channel'].Value

$wasmTarget = 'wasm32-wasip3'
$targetsMatch = [regex]::Match($toolchainConfiguration, '(?m)^targets\s*=\s*\[(?<targets>[^\]]*)\]')
if ($targetsMatch.Success) {
    foreach ($match in [regex]::Matches($targetsMatch.Groups['targets'].Value, '"([^"]+)"')) {
        if ($match.Groups[1].Value -like 'wasm32-*') {
            $wasmTarget = $match.Groups[1].Value
            break
        }
    }
}

$manifest = [IO.File]::ReadAllText($manifestPath, [Text.Encoding]::UTF8)
$packageSectionMatch = [regex]::Match($manifest, '(?ms)^\[package\]\s*(?<body>.*?)(?:^\[|\z)')
if (-not $packageSectionMatch.Success) {
    throw 'Cargo.toml 中未找到 [package] 段。'
}
$packageVersionMatch = [regex]::Match($packageSectionMatch.Groups['body'].Value, '(?m)^version\s*=\s*"(?<version>[^"]+)"')
if (-not $packageVersionMatch.Success) {
    throw 'Cargo.toml 中未找到 package version。'
}

$expectedPackageVersion = "$releaseLine.0"
if ($packageVersionMatch.Groups['version'].Value -ne $expectedPackageVersion) {
    throw "Cargo.toml 版本必须为 $expectedPackageVersion，与 build/version.txt 不匹配。"
}

$lockPath = Join-Path $projectRoot 'Cargo.lock'
$lockContent = [IO.File]::ReadAllText($lockPath, [Text.Encoding]::UTF8)
$pumpkinVersionMatch = [regex]::Match($lockContent, '(?m)^\[\[package\]\]\r?\nname = "pumpkin-plugin-api"\r?\nversion = "(?<version>[^"]+)"\r?\nsource = "git\+https://github\.com/Pumpkin-MC/Pumpkin\.git')
if (-not $pumpkinVersionMatch.Success) {
    throw 'Cargo.lock 中未找到 Pumpkin Plugin API 版本。'
}
$pumpkinSemver = $pumpkinVersionMatch.Groups['version'].Value -replace '\+.*$', ''
if ($pumpkinSemver -notmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$') {
    throw "无效 Pumpkin Plugin API 版本：$pumpkinSemver"
}

if ($Release) {
    $artifactVersion = "v$releaseLine+$pumpkinSemver"
} else {
    $timestamp = (Get-Date).ToUniversalTime().ToString('yyyyMMddHHmm', [Globalization.CultureInfo]::InvariantCulture)
    $artifactVersion = "$releaseLine.0-dev.$timestamp+$pumpkinSemver"
}

if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $destinationDirectory = Join-Path $projectRoot 'publish'
} elseif ([IO.Path]::IsPathRooted($OutputDirectory)) {
    $destinationDirectory = $OutputDirectory
} else {
    $destinationDirectory = Join-Path $projectRoot $OutputDirectory
}
$destinationDirectory = [IO.Path]::GetFullPath($destinationDirectory)

$artifactName = "tpsbar-$artifactVersion.wasm"
$destinationPath = Join-Path $destinationDirectory $artifactName
$archivePath = Join-Path $destinationDirectory "tpsbar-$artifactVersion.zip"

if (Test-Path -LiteralPath $destinationPath) {
    throw "目标产物已存在，拒绝覆盖：$destinationPath"
}
if (Test-Path -LiteralPath $archivePath) {
    throw "目标分发包已存在，拒绝覆盖：$archivePath"
}

$requiredRootFiles = @(
    (Join-Path $projectRoot 'LICENSE')
    (Join-Path $projectRoot 'NOTICE')
    (Join-Path $projectRoot 'THIRD-PARTY-NOTICES.md')
)
foreach ($requiredFile in $requiredRootFiles) {
    if (-not (Test-Path -LiteralPath $requiredFile -PathType Leaf)) {
        throw "缺少必需的分发文件：$requiredFile"
    }
    if ((Get-Item -LiteralPath $requiredFile).Length -le 0) {
        throw "分发文件为空：$requiredFile"
    }
}

$licensesDirectory = Join-Path $projectRoot 'LICENSES'
if (-not (Test-Path -LiteralPath $licensesDirectory -PathType Container)) {
    throw "缺少许可证目录：$licensesDirectory"
}
[string[]]$licenseFiles = @([IO.Directory]::EnumerateFiles($licensesDirectory))
if ($licenseFiles.Length -eq 0) {
    throw "许可证目录为空：$licensesDirectory"
}
[Array]::Sort($licenseFiles, [StringComparer]::Ordinal)

$cargoHome = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
    $env:CARGO_HOME
} else {
    $userHome = [Environment]::GetFolderPath('UserProfile')
    if ([string]::IsNullOrWhiteSpace($userHome)) {
        $userHome = $HOME
    }
    if ([string]::IsNullOrWhiteSpace($userHome)) {
        $null
    } else {
        Join-Path $userHome '.cargo'
    }
}

$unitSeparator = [string][char]0x1F
$hadEncodedRustflags = Test-Path -LiteralPath 'Env:CARGO_ENCODED_RUSTFLAGS'
$previousEncodedRustflags = $env:CARGO_ENCODED_RUSTFLAGS
$rustflags = [Collections.Generic.List[string]]::new()
if ($hadEncodedRustflags) {
    if (-not [string]::IsNullOrEmpty($previousEncodedRustflags)) {
        foreach ($flag in $previousEncodedRustflags.Split([char[]]@([char]0x1F))) {
            if (-not [string]::IsNullOrEmpty($flag)) {
                [void]$rustflags.Add($flag)
            }
        }
    }
} elseif (-not [string]::IsNullOrWhiteSpace($env:RUSTFLAGS)) {
    foreach ($flag in ($env:RUSTFLAGS.Trim() -split '\s+')) {
        if (-not [string]::IsNullOrEmpty($flag)) {
            [void]$rustflags.Add($flag)
        }
    }
}

foreach ($flag in (Get-RemapPathPrefixes -SourcePath $projectRoot -TargetPrefix '/src')) {
    [void]$rustflags.Add($flag)
}
if (-not [string]::IsNullOrWhiteSpace($cargoHome)) {
    foreach ($flag in (Get-RemapPathPrefixes -SourcePath $cargoHome -TargetPrefix '/cargo')) {
        [void]$rustflags.Add($flag)
    }
}

$hadBuildVersion = Test-Path -LiteralPath 'Env:TPSBAR_BUILD_VERSION'
$previousBuildVersion = $env:TPSBAR_BUILD_VERSION
$env:TPSBAR_BUILD_VERSION = if ($Release) { "$releaseLine.0+$pumpkinSemver" } else { $artifactVersion }
$env:CARGO_ENCODED_RUSTFLAGS = $rustflags -join $unitSeparator
Push-Location -LiteralPath $projectRoot
try {
    & rustup run $toolchain cargo build --locked --release --target $wasmTarget
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo 构建失败，退出代码：$LASTEXITCODE"
    }
} finally {
    Pop-Location
    if ($hadBuildVersion) {
        $env:TPSBAR_BUILD_VERSION = $previousBuildVersion
    } else {
        Remove-Item -LiteralPath 'Env:TPSBAR_BUILD_VERSION' -ErrorAction SilentlyContinue
    }
    if ($hadEncodedRustflags) {
        $env:CARGO_ENCODED_RUSTFLAGS = $previousEncodedRustflags
    } else {
        Remove-Item -LiteralPath 'Env:CARGO_ENCODED_RUSTFLAGS' -ErrorAction SilentlyContinue
    }
}

$sourceArtifact = Join-Path $projectRoot "target/$wasmTarget/release/tpsbar.wasm"
if (-not (Test-Path -LiteralPath $sourceArtifact -PathType Leaf)) {
    throw "未找到构建产物：$sourceArtifact"
}

[IO.Directory]::CreateDirectory($destinationDirectory) | Out-Null
if (Test-Path -LiteralPath $destinationPath) {
    throw "目标产物已存在，拒绝覆盖：$destinationPath"
}
if (Test-Path -LiteralPath $archivePath) {
    throw "目标分发包已存在，拒绝覆盖：$archivePath"
}

$wasmCopied = $false
$archiveStream = $null
$archive = $null
$archiveCompleted = $false
try {
    [IO.File]::Copy($sourceArtifact, $destinationPath)
    $wasmCopied = $true

    # 同时提供包含许可证的完整分发包；独立 WASM 仍可直接安装。
    $archiveStream = [IO.File]::Open($archivePath, [IO.FileMode]::CreateNew)
    $archive = [IO.Compression.ZipArchive]::new($archiveStream, [IO.Compression.ZipArchiveMode]::Create)

    $distributionFiles = @($destinationPath) + $requiredRootFiles
    foreach ($item in $distributionFiles) {
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive,
            $item,
            [IO.Path]::GetFileName($item),
            [IO.Compression.CompressionLevel]::Optimal
        ) | Out-Null
    }
    foreach ($file in $licenseFiles) {
        $entryName = 'LICENSES/' + [IO.Path]::GetFileName($file)
        [IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive,
            $file,
            $entryName,
            [IO.Compression.CompressionLevel]::Optimal
        ) | Out-Null
    }

    $archiveCompleted = $true
} finally {
    if ($null -ne $archive) {
        $archive.Dispose()
    }
    if ($null -ne $archiveStream) {
        $archiveStream.Dispose()
    }
    if (-not $archiveCompleted) {
        if (Test-Path -LiteralPath $archivePath) {
            Remove-Item -LiteralPath $archivePath -Force -ErrorAction SilentlyContinue
        }
        if ($wasmCopied -and (Test-Path -LiteralPath $destinationPath)) {
            Remove-Item -LiteralPath $destinationPath -Force -ErrorAction SilentlyContinue
        }
    }
}

Write-Host "已生成：$destinationPath"
Write-Host "已生成：$archivePath"
