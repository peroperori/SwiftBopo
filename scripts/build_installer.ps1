<#
.SYNOPSIS
    Build all release binaries, pack the embedded payload ZIP, compile the single-file native
    Windows GUI installer (dist\SwiftBopo-Setup-x64.exe), and produce the Portable ZIP.
#>
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$DistDir = Join-Path $Root "dist"
$StageDir = Join-Path $Root "target\installer_stage"
$PayloadZip = Join-Path $Root "target\installer_payload.zip"
$PortableZip = Join-Path $DistDir "SwiftBopo-v1.1.0-win64-portable.zip"
$SetupExe = Join-Path $DistDir "SwiftBopo-Setup-x64.exe"

if (-not (Test-Path "data\compiled\zhuyin.bin")) {
    Write-Host "Compiled dictionary missing; building base dictionary first..." -ForegroundColor Cyan
    & "$PSScriptRoot\fetch_gboard_packs.ps1" -DownloadBaseLexicon -Build
}

Write-Host "[1/4] Building release workspace binaries..." -ForegroundColor Cyan
cargo build --release --workspace
if ($LASTEXITCODE -ne 0) { throw "Workspace release build failed." }

Write-Host "[2/4] Staging distribution payload & Portable ZIP..." -ForegroundColor Cyan
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force -Path (Join-Path $StageDir "data") | Out-Null
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

Copy-Item "target\release\zhuyin_tsf_dll.dll" $StageDir
Copy-Item "target\release\zhuyin-server.exe" $StageDir
Copy-Item "target\release\zhuyin-sandbox.exe" $StageDir
Copy-Item "target\release\zhuyin-dict-builder.exe" $StageDir
Copy-Item "data\compiled\zhuyin.bin" (Join-Path $StageDir "data\zhuyin.bin")
Copy-Item "README.md" $StageDir

if (Test-Path $PayloadZip) { Remove-Item -Force $PayloadZip }
if (Test-Path $PortableZip) { Remove-Item -Force $PortableZip }

# Build clean ZIP with forward-slash relative paths using .NET Compression API
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zipStream = [System.IO.File]::Create($PayloadZip)
$archive = New-Object System.IO.Compression.ZipArchive($zipStream, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    Get-ChildItem -Path $StageDir -Recurse -File | ForEach-Object {
        $rel = $_.FullName.Substring($StageDir.Length + 1).Replace('\', '/')
        [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile(
            $archive,
            $_.FullName,
            $rel,
            [System.IO.Compression.CompressionLevel]::Optimal
        ) | Out-Null
    }
} finally {
    $archive.Dispose()
    $zipStream.Dispose()
}

# Portable ZIP includes everything + convenience launcher bat
Copy-Item $PayloadZip $PortableZip

Write-Host "[3/4] Compiling single-file Windows GUI Setup EXE (with embedded UAC manifest)..." -ForegroundColor Cyan
$env:ZHUYIN_PAYLOAD_ZIP = $PayloadZip
cargo build --release --manifest-path "crates\zhuyin-installer\Cargo.toml" --target-dir "target"
if ($LASTEXITCODE -ne 0) { throw "Installer build failed." }

# Retry copy briefly in case Windows Defender real-time scan holds a short read lock on the freshly linked EXE
for ($attempt = 1; $attempt -le 8; $attempt++) {
    try {
        Copy-Item "target\release\zhuyin-installer.exe" $SetupExe -Force
        break
    } catch {
        if ($attempt -eq 8) { throw }
        Start-Sleep -Milliseconds 400
    }
}

Write-Host "[4/4] Generating SHA-256 checksums..." -ForegroundColor Cyan
$hashes = Get-FileHash -Algorithm SHA256 $SetupExe, $PortableZip | ForEach-Object {
    "$($_.Hash)  $(Split-Path -Leaf $_.Path)"
}
$hashes | Set-Content (Join-Path $DistDir "SHA256SUMS.txt") -Encoding UTF8

Write-Host "`n=== Installer Package Build Complete ===" -ForegroundColor Green
Get-Item $SetupExe, $PortableZip, (Join-Path $DistDir "SHA256SUMS.txt") |
    Select-Object Name, @{N='SizeMB';E={[math]::Round($_.Length/1MB,2)}}, FullName | Format-Table -AutoSize
