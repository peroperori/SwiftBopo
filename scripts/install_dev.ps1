<#
.SYNOPSIS
    Build and register the lightweight Windows TSF DLL (requires Administrator) and start zhuyin-server.
#>
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$isAdmin = ([Security.Principal.WindowsPrincipal] [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Warning "Registering a Windows TSF DLL requires Administrator privileges."
    Write-Host "Please run PowerShell as Administrator and re-run: .\scripts\install_dev.ps1" -ForegroundColor Yellow
    exit 1
}

if (-not (Test-Path "data\compiled\zhuyin.bin")) {
    Write-Host "Compiled dictionary missing; building base dictionary first..." -ForegroundColor Cyan
    & "$PSScriptRoot\fetch_gboard_packs.ps1" -DownloadBaseLexicon -Build
}

Write-Host "Building release binaries (zhuyin-tsf-dll + zhuyin-server)..." -ForegroundColor Cyan
cargo build --release -p zhuyin-tsf-dll -p zhuyin-server

$dllPath = Join-Path $Root "target\release\zhuyin_tsf_dll.dll"
Write-Host "Registering TSF COM DLL: $dllPath" -ForegroundColor Cyan
regsvr32 /s $dllPath

Write-Host "Starting background zhuyin-server (de-elevated via explorer.exe)..." -ForegroundColor Green
Start-Process -FilePath "explorer.exe" -ArgumentList @((Join-Path $Root "target\release\zhuyin-server.exe"))

Write-Host "Done! Switch input language in Windows taskbar (Win + Space) to 'SwiftBopo輸入法'." -ForegroundColor Green
