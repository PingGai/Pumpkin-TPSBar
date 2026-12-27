[CmdletBinding()]
param(
    [string]$ArtifactDirectory,
    [string]$ExpectedVersion,
    [switch]$SkipArtifacts,
    [switch]$SkipChecksumsWrite
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Get-StreamSha256Hex {
    param(
        [Parameter(Mandatory)]
        [IO.Stream]$Stream
    )

    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $hashBytes = $sha256.ComputeHash($Stream)
        return ([BitConverter]::ToString($hashBytes)).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha256.Dispose()
    }
}

function Get-FileSha256Hex {
    param(
        [Parameter(Mandatory)]
        [string]$LiteralPath
    )

    $stream = [IO.File]::OpenRead($LiteralPath)
    try {
        return Get-StreamSha256Hex -Stream $stream
    } finally {
        $stream.Dispose()
    }
}

function Test-WasmContainsLocalPath {
    param(
        [Parameter(Mandatory)]
        [string]$WasmLatin1,
        [Parameter(Mandatory)]
        [Text.Encoding]$Latin1,
        [string]$SourcePath
    )

    if ([string]::IsNullOrWhiteSpace($SourcePath)) {
        return $false
    }
    $normalized = [IO.Path]::GetFullPath($SourcePath).TrimEnd('\', '/')
    if ($normalized.Length -lt 4 -or $normalized -ceq '/src' -or $normalized -ceq '/cargo') {
        return $false
    }

    $utf8Bytes = [Text.Encoding]::UTF8.GetBytes($normalized)
    if ($normalized -match '^[A-Za-z]:') {
        $sb = [Text.StringBuilder]::new($utf8Bytes.Length * 4)
        foreach ($byte in $utf8Bytes) {
            if (($byte -ge 0x41 -and $byte -le 0x5A) -or ($byte -ge 0x61 -and $byte -le 0x7A)) {
                $upper = [char]($byte -band 0xDF)
                $lower = [char]($byte -bor 0x20)
                [void]$sb.Append('[').Append($upper).Append($lower).Append(']')
            } elseif ($byte -eq 0x5C -or $byte -eq 0x2F) {
                [void]$sb.Append('[\\/]')
            } elseif (($byte -ge 0x30 -and $byte -le 0x39) -or $byte -eq 0x2D -or $byte -eq 0x5F) {
                [void]$sb.Append([char]$byte)
            } else {
                [void]$sb.AppendFormat('\x{0:X2}', $byte)
            }
        }
        $regex = [regex]::new($sb.ToString(), [Text.RegularExpressions.RegexOptions]::CultureInvariant)
        return $regex.IsMatch($WasmLatin1)
    }

    $needle = $Latin1.GetString($utf8Bytes)
    return ($WasmLatin1.IndexOf($needle, [StringComparison]::Ordinal) -ge 0)
}

$projectRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

# 1. 校验版本、工具链与 Cargo.lock 一致性
$versionPath = Join-Path $projectRoot 'build/version.txt'
$manifestPath = Join-Path $projectRoot 'Cargo.toml'
$toolchainPath = Join-Path $projectRoot 'rust-toolchain.toml'
$lockPath = Join-Path $projectRoot 'Cargo.lock'

$releaseLine = ([IO.File]::ReadAllText($versionPath, [Text.Encoding]::UTF8)).Trim()
if ($releaseLine -notmatch '^\d+\.\d+$') {
    throw "无效发布线版本：$releaseLine（build/version.txt 只能写 major.minor）"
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
if ($packageVersionMatch.Groups['version'].Value -cne $expectedPackageVersion) {
    throw "Cargo.toml 版本 ($($packageVersionMatch.Groups['version'].Value)) 与 build/version.txt ($expectedPackageVersion) 不匹配。"
}

$toolchainConfiguration = [IO.File]::ReadAllText($toolchainPath, [Text.Encoding]::UTF8)
$channelMatch = [regex]::Match($toolchainConfiguration, '(?m)^channel\s*=\s*"(?<channel>[^"]+)"')
if (-not $channelMatch.Success) {
    throw 'rust-toolchain.toml 中未找到 channel。'
}
$wasmTarget = $null
$targetsMatch = [regex]::Match($toolchainConfiguration, '(?m)^targets\s*=\s*\[(?<targets>[^\]]*)\]')
if ($targetsMatch.Success) {
    foreach ($match in [regex]::Matches($targetsMatch.Groups['targets'].Value, '"([^"]+)"')) {
        if ($match.Groups[1].Value -like 'wasm32-*') {
            $wasmTarget = $match.Groups[1].Value
            break
        }
    }
}
if ([string]::IsNullOrWhiteSpace($wasmTarget)) {
    throw 'rust-toolchain.toml 中未找到 wasm32-* target。'
}

$lockContent = [IO.File]::ReadAllText($lockPath, [Text.Encoding]::UTF8)
$pumpkinVersionMatch = [regex]::Match($lockContent, '(?m)^\[\[package\]\]\r?\nname = "pumpkin-plugin-api"\r?\nversion = "(?<version>[^"]+)"\r?\nsource = "git\+https://github\.com/Pumpkin-MC/Pumpkin\.git')
if (-not $pumpkinVersionMatch.Success) {
    throw 'Cargo.lock 中未找到 Pumpkin Plugin API 版本。'
}
$pumpkinFullVersion = $pumpkinVersionMatch.Groups['version'].Value
$pumpkinSemver = $pumpkinFullVersion -replace '\+.*$', ''
if ($pumpkinSemver -notmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$') {
    throw "无效 Pumpkin Plugin API 版本：$pumpkinSemver"
}

# 2. 校验主许可证、THIRD-PARTY-NOTICES.md 与 LICENSES/ 一致性
$licensePath = Join-Path $projectRoot 'LICENSE'
$noticePath = Join-Path $projectRoot 'NOTICE'
$thirdPartyPath = Join-Path $projectRoot 'THIRD-PARTY-NOTICES.md'
$licensesDirectory = Join-Path $projectRoot 'LICENSES'

foreach ($requiredPath in @($licensePath, $noticePath, $thirdPartyPath)) {
    if (-not (Test-Path -LiteralPath $requiredPath -PathType Leaf)) {
        throw "缺少必需许可证文件：$requiredPath"
    }
    if ((Get-Item -LiteralPath $requiredPath).Length -le 0) {
        throw "许可证文件为空：$requiredPath"
    }
}

if (-not (Test-Path -LiteralPath $licensesDirectory -PathType Container)) {
    throw "缺少许可证目录：$licensesDirectory"
}

$thirdPartyContent = [IO.File]::ReadAllText($thirdPartyPath, [Text.Encoding]::UTF8)

$expectedTargetMarker = "生成目标：``$wasmTarget``"
if (-not $thirdPartyContent.Contains($expectedTargetMarker)) {
    throw "THIRD-PARTY-NOTICES.md 缺少当前生成目标标记：$expectedTargetMarker"
}

$escapedPumpkinVersion = [regex]::Escape($pumpkinFullVersion)
if (-not [regex]::IsMatch($thirdPartyContent, "(?m)^- ``pumpkin-plugin-api $escapedPumpkinVersion``(?:\s|$)")) {
    throw "THIRD-PARTY-NOTICES.md 中的 pumpkin-plugin-api 版本与 Cargo.lock ($pumpkinFullVersion) 不一致。"
}
if (-not $thirdPartyContent.Contains("(Pumpkin $pumpkinFullVersion)")) {
    throw "THIRD-PARTY-NOTICES.md 中的构建时 WIT 版本与 Cargo.lock ($pumpkinFullVersion) 不一致。"
}
if (-not $thirdPartyContent.Contains('LICENSES/Pumpkin-plugin-WIT-Apache-2.0.txt')) {
    throw 'THIRD-PARTY-NOTICES.md 缺少 LICENSES/Pumpkin-plugin-WIT-Apache-2.0.txt 引用。'
}

$expectedLicenseFiles = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
$spdxMatches = [regex]::Matches($thirdPartyContent, '(?m)^### .+（(?<id>[^）]+)）\s*$')
if ($spdxMatches.Count -eq 0) {
    throw 'THIRD-PARTY-NOTICES.md 中未解析到任何 SPDX 许可证章节。'
}
foreach ($match in $spdxMatches) {
    $safeId = $match.Groups['id'].Value -replace '[^A-Za-z0-9._+-]', '_'
    [void]$expectedLicenseFiles.Add("$safeId.txt")
}
[void]$expectedLicenseFiles.Add('Pumpkin-plugin-WIT-Apache-2.0.txt')

$actualLicenseItems = @(Get-ChildItem -LiteralPath $licensesDirectory -File)
if ($actualLicenseItems.Count -eq 0) {
    throw "LICENSES 目录为空：$licensesDirectory"
}
$actualLicenseFiles = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($item in $actualLicenseItems) {
    if ($item.Length -le 0) {
        throw "LICENSES 文件为空：$($item.FullName)"
    }
    [void]$actualLicenseFiles.Add($item.Name)
}

$missingLicenses = @($expectedLicenseFiles | Where-Object { -not $actualLicenseFiles.Contains($_) } | Sort-Object)
$extraLicenses = @($actualLicenseFiles | Where-Object { -not $expectedLicenseFiles.Contains($_) } | Sort-Object)
if ($missingLicenses.Count -gt 0 -or $extraLicenses.Count -gt 0) {
    throw "LICENSES/ 与 THIRD-PARTY-NOTICES.md 不一致。缺失：[$($missingLicenses -join ', ')]；多余：[$($extraLicenses -join ', ')]"
}

Write-Host "元数据与许可证校验通过：releaseLine=$releaseLine, pumpkin=$pumpkinFullVersion, target=$wasmTarget, licenses=$($actualLicenseItems.Count)"

if ($SkipArtifacts -or [string]::IsNullOrWhiteSpace($ArtifactDirectory)) {
    return
}

# 3. 校验构建产物（WASM、ZIP 内容与 SHA-256、SHA256SUMS.txt）
$resolvedArtifactDir = if ([IO.Path]::IsPathRooted($ArtifactDirectory)) {
    [IO.Path]::GetFullPath($ArtifactDirectory)
} else {
    [IO.Path]::GetFullPath((Join-Path $projectRoot $ArtifactDirectory))
}

if (-not (Test-Path -LiteralPath $resolvedArtifactDir -PathType Container)) {
    throw "产物目录不存在：$resolvedArtifactDir"
}

$wasmFiles = @(Get-ChildItem -LiteralPath $resolvedArtifactDir -Filter 'tpsbar-*.wasm' -File)
if ($wasmFiles.Count -ne 1) {
    throw "预期产物目录包含恰好 1 个 tpsbar-*.wasm，实际找到 $($wasmFiles.Count) 个。"
}
$zipFiles = @(Get-ChildItem -LiteralPath $resolvedArtifactDir -Filter 'tpsbar-*.zip' -File)
if ($zipFiles.Count -ne 1) {
    throw "预期产物目录包含恰好 1 个 tpsbar-*.zip，实际找到 $($zipFiles.Count) 个。"
}

$wasmFile = $wasmFiles[0]
$zipFile = $zipFiles[0]
$builtVersion = $wasmFile.BaseName.Substring('tpsbar-'.Length)
$expectedZipName = "tpsbar-$builtVersion.zip"
if ($zipFile.Name -cne $expectedZipName) {
    throw "ZIP 文件名 ($($zipFile.Name)) 与 WASM 版本 ($expectedZipName) 不匹配。"
}
if (-not [string]::IsNullOrWhiteSpace($ExpectedVersion) -and ($builtVersion -cne $ExpectedVersion)) {
    throw "产物版本 ($builtVersion) 与预期版本 ($ExpectedVersion) 不匹配。"
}

if ($wasmFile.Length -lt 8) {
    throw "WASM 产物异常过小：$($wasmFile.Length) 字节。"
}
$magicStream = [IO.File]::OpenRead($wasmFile.FullName)
try {
    $magic = [byte[]]::new(4)
    $bytesRead = $magicStream.Read($magic, 0, 4)
    if ($bytesRead -ne 4 -or $magic[0] -ne 0x00 -or $magic[1] -ne 0x61 -or $magic[2] -ne 0x73 -or $magic[3] -ne 0x6D) {
        throw "WASM 文件头无效（非 \0asm 魔数）：$($wasmFile.FullName)"
    }
} finally {
    $magicStream.Dispose()
}

# 校验构建产物未残留本机绝对路径（项目目录与 Cargo 目录）。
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
$pathChecks = @(
    @{ Label = 'projectRoot'; Path = $projectRoot }
    @{ Label = 'cargoHome'; Path = $cargoHome }
)
$latin1 = [Text.Encoding]::GetEncoding(28591)
$wasmRaw = $latin1.GetString([IO.File]::ReadAllBytes($wasmFile.FullName))
foreach ($check in $pathChecks) {
    if (Test-WasmContainsLocalPath -WasmLatin1 $wasmRaw -Latin1 $latin1 -SourcePath $check.Path) {
        throw "WASM 产物残留本机路径（$($check.Label)）：$($wasmFile.FullName)"
    }
}

if ($zipFile.Length -le 0) {
    throw "ZIP 分发包为空：$($zipFile.FullName)"
}

$expectedZipSources = [Collections.Generic.Dictionary[string, string]]::new([StringComparer]::Ordinal)
$expectedZipSources.Add($wasmFile.Name, $wasmFile.FullName)
$expectedZipSources.Add('LICENSE', $licensePath)
$expectedZipSources.Add('NOTICE', $noticePath)
$expectedZipSources.Add('THIRD-PARTY-NOTICES.md', $thirdPartyPath)
foreach ($item in $actualLicenseItems) {
    $expectedZipSources.Add("LICENSES/$($item.Name)", $item.FullName)
}

$zipArchive = [IO.Compression.ZipFile]::OpenRead($zipFile.FullName)
try {
    $seenEntries = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($entry in $zipArchive.Entries) {
        if ($entry.FullName.Contains('\')) {
            throw "ZIP 条目包含反斜杠路径分隔符：$($entry.FullName)"
        }
        if (-not $seenEntries.Add($entry.FullName)) {
            throw "ZIP 包含重复条目：$($entry.FullName)"
        }
        if (-not $expectedZipSources.ContainsKey($entry.FullName)) {
            throw "ZIP 包含未预期的条目：$($entry.FullName)"
        }

        $sourceFile = $expectedZipSources[$entry.FullName]
        $expectedHash = Get-FileSha256Hex -LiteralPath $sourceFile
        $entryStream = $entry.Open()
        try {
            $entryHash = Get-StreamSha256Hex -Stream $entryStream
        } finally {
            $entryStream.Dispose()
        }
        if ($entryHash -cne $expectedHash) {
            throw "ZIP 条目 $($entry.FullName) 的 SHA-256 ($entryHash) 与源文件 ($expectedHash) 不一致。"
        }
    }

    $missingEntries = @($expectedZipSources.Keys | Where-Object { -not $seenEntries.Contains($_) } | Sort-Object)
    if ($missingEntries.Count -gt 0) {
        throw "ZIP 缺少必需条目：[$($missingEntries -join ', ')]"
    }
} finally {
    $zipArchive.Dispose()
}

$wasmSha256 = Get-FileSha256Hex -LiteralPath $wasmFile.FullName
$zipSha256 = Get-FileSha256Hex -LiteralPath $zipFile.FullName

$checksumRecords = @(
    [pscustomobject]@{ Name = $wasmFile.Name; Path = $wasmFile.FullName; Hash = $wasmSha256 }
    [pscustomobject]@{ Name = $zipFile.Name; Path = $zipFile.FullName; Hash = $zipSha256 }
) | Sort-Object -Property Name

$sumsPath = Join-Path $resolvedArtifactDir 'SHA256SUMS.txt'
if (-not $SkipChecksumsWrite) {
    $lines = foreach ($record in $checksumRecords) {
        "$($record.Hash)  $($record.Name)"
    }
    $content = ($lines -join "`n") + "`n"
    [IO.File]::WriteAllText($sumsPath, $content, [Text.UTF8Encoding]::new($false))
}

if (-not (Test-Path -LiteralPath $sumsPath -PathType Leaf)) {
    throw "缺少校验和文件：$sumsPath"
}

$rawSums = [IO.File]::ReadAllText($sumsPath, [Text.Encoding]::UTF8)
if ($rawSums.Contains("`r")) {
    throw 'SHA256SUMS.txt 必须使用 LF 换行符。'
}
$sumLines = @($rawSums.Split("`n") | Where-Object { $_ -ne '' })
if ($sumLines.Count -ne $checksumRecords.Count) {
    throw "SHA256SUMS.txt 行数 ($($sumLines.Count)) 与预期产物数 ($($checksumRecords.Count)) 不一致。"
}

$verifiedNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($line in $sumLines) {
    $lineMatch = [regex]::Match($line, '^(?<hash>[0-9a-f]{64})  (?<name>[^\r\n/\\]+)$')
    if (-not $lineMatch.Success) {
        throw "SHA256SUMS.txt 格式无效：$line"
    }
    $name = $lineMatch.Groups['name'].Value
    $recordedHash = $lineMatch.Groups['hash'].Value
    $targetPath = Join-Path $resolvedArtifactDir $name
    if (-not (Test-Path -LiteralPath $targetPath -PathType Leaf)) {
        throw "SHA256SUMS.txt 引用了不存在的文件：$name"
    }
    $actualHash = Get-FileSha256Hex -LiteralPath $targetPath
    if ($actualHash -cne $recordedHash) {
        throw "SHA256SUMS.txt 校验失败：$name 预期 $recordedHash，实际 $actualHash"
    }
    [void]$verifiedNames.Add($name)
}
foreach ($record in $checksumRecords) {
    if (-not $verifiedNames.Contains($record.Name)) {
        throw "SHA256SUMS.txt 缺少产物记录：$($record.Name)"
    }
}

Write-Host "产物校验通过：version=$builtVersion"
Write-Host "  $($wasmFile.Name) ($($wasmFile.Length) B, local paths stripped) SHA256=$wasmSha256"
Write-Host "  $($zipFile.Name) ($($zipFile.Length) B, $($expectedZipSources.Count) entries) SHA256=$zipSha256"
Write-Host "  SHA256SUMS.txt verified ($($sumLines.Count) entries)"
