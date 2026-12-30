# 打包 Windows 应用：构建 release 并组装免安装便携目录 + zip；可选 NSIS 安装器。
# 用法（Windows PowerShell）：pwsh -File scripts/bundle-windows.ps1 [-NoBuild]
# 产物：target/NovelGenius-windows/（便携目录）、target/NovelGenius-windows-portable.zip
#       若安装 makensis 且存在 scripts/windows/installer.nsi，另生成 target/NovelGenius-Setup.exe
# 注意：本脚本在 Windows 上运行；gpui Windows 后端（DirectX 11/DirectWrite）已在实机验证。
param([switch]$NoBuild)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

# 直接从 cargo 构建产物 JSON 取可执行文件真实路径——同时尊重 CARGO_TARGET_DIR、
# .cargo/config 的 build.target-dir 与 --target triple，避免误复制默认目录旧二进制。
$Bin = $null
$Icon = "crates/app/resources/novel-genius.ico"
$Dir = "target/NovelGenius-windows"

if (-not (Test-Path $Icon)) {
    throw "未找到 Windows 图标 $Icon，请先提供 crates/app/resources/novel-genius.ico。"
}

if (-not $NoBuild) {
    Write-Host "==> 构建 release（novel-genius-app）…"
    $artifact = cargo build --release -p novel-genius-app --message-format=json-render-diagnostics |
        ForEach-Object { try { $_ | ConvertFrom-Json } catch { $null } } |
        Where-Object { $_.reason -eq "compiler-artifact" -and $_.executable -and $_.target.name -eq "novel-genius" } |
        Select-Object -Last 1
    if ($LASTEXITCODE -ne 0) { throw "cargo build 失败" }
    if ($artifact) { $Bin = $artifact.executable }
}

# -NoBuild 回退：用 cargo metadata 解析真实产物目录（尊重 config 与环境变量）。
if (-not $Bin) {
    $meta = cargo metadata --no-deps --format-version=1 | ConvertFrom-Json
    $Bin = Join-Path $meta.target_directory "release/novel-genius.exe"
}

if (-not (Test-Path $Bin)) {
    throw "未找到 $Bin，请先构建。"
}

Write-Host "==> 组装便携目录 $Dir …"
if (Test-Path $Dir) { Remove-Item -Recurse -Force $Dir }
New-Item -ItemType Directory -Force -Path $Dir | Out-Null
Copy-Item $Bin "$Dir/novel-genius.exe"
Copy-Item $Icon "$Dir/NovelGenius.ico"
if (Test-Path "README.md") { Copy-Item "README.md" "$Dir/README.md" }
if (Test-Path "LICENSE") { Copy-Item "LICENSE" "$Dir/LICENSE" }

$Zip = "target/NovelGenius-windows-portable.zip"
if (Test-Path $Zip) { Remove-Item -Force $Zip }
Write-Host "==> 压缩 $Zip …"
Compress-Archive -Path "$Dir/*" -DestinationPath $Zip

# 可选：NSIS 安装器（需 makensis 在 PATH）。
$Nsi = "scripts/windows/installer.nsi"
$MakeNsis = Get-Command makensis -ErrorAction SilentlyContinue
if ($MakeNsis -and (Test-Path $Nsi)) {
    Write-Host "==> 生成 NSIS 安装器…"
    & makensis /DROOT="$Root" /DBIN="$Bin" $Nsi
    if ($LASTEXITCODE -ne 0) { Write-Warning "makensis 失败（便携 zip 仍可用）" }
} else {
    Write-Host "（跳过 NSIS：未安装 makensis 或缺少 $Nsi；便携 zip 已可用）"
}

Write-Host "==> 完成：$Dir 与 $Zip"
Write-Host "    运行：$Dir/novel-genius.exe [小说.txt]"
