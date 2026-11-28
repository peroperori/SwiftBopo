<#
.SYNOPSIS
    Unregister SwiftBopo TSF DLL (requires Administrator) and stop zhuyin-server.
#>
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

Get-Process -Name "zhuyin-server" -ErrorAction SilentlyContinue | Stop-Process -Force
$dllPath = Join-Path $Root "target\release\zhuyin_tsf_dll.dll"
if (Test-Path $dllPath) {
    regsvr32 /u /s $dllPath
    Write-Host "Unregistered $dllPath" -ForegroundColor Green
}
