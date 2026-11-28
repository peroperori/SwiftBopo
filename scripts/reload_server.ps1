<#
.SYNOPSIS
    Hot-reload zhuyin-server without logging out of Windows or touching the registered TSF DLL!
#>
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

Write-Host "Rebuilding zhuyin-server..." -ForegroundColor Cyan
cargo build --release -p zhuyin-server

Write-Host "Launching new zhuyin-server (automatically hands off IPC pipe from previous instance)..." -ForegroundColor Green
Start-Process -FilePath (Join-Path $Root "target\release\zhuyin-server.exe") `
    -ArgumentList @("--dict", (Join-Path $Root "data\compiled\zhuyin.bin")) `
    -WorkingDirectory $Root
