<#
.SYNOPSIS
    Helper script to fetch Gboard Superpacks / HMM Traditional Chinese Zhuyin packs
    or download the open-source libchewing-data Taiwan Zhuyin lexicon baseline, then compile zhuyin.bin.

.EXAMPLE
    # Download open-source Taiwan Zhuyin baseline (word.csv + tsi.csv) and build zhuyin.bin immediately
    .\scripts\fetch_gboard_packs.ps1 -DownloadBaseLexicon -Build

.EXAMPLE
    # Inspect and extract a local Gboard APK
    .\scripts\fetch_gboard_packs.ps1 -FromApk "data\raw_gboard\gboard.apk" -Build

.EXAMPLE
    # Pull Gboard Superpacks from a rooted Android device / AVD emulator via adb
    .\scripts\fetch_gboard_packs.ps1 -FromAdb -Build
#>
param(
    [switch]$DownloadBaseLexicon,
    [string]$FromApk,
    [switch]$FromAdb,
    [switch]$Build
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$ChewingDir = Join-Path $Root "data\dict_ext\chewing"
$RawGboardDir = Join-Path $Root "data\raw_gboard"
$ExtractedDir = Join-Path $RawGboardDir "extracted"

if ($DownloadBaseLexicon) {
    New-Item -ItemType Directory -Force -Path $ChewingDir | Out-Null
    $baseUrl = "https://raw.githubusercontent.com/chewing/libchewing-data/main/dict/chewing"
    foreach ($f in @("word.csv", "tsi.csv")) {
        $dest = Join-Path $ChewingDir $f
        Write-Host "Downloading $f from chewing/libchewing-data..." -ForegroundColor Cyan
        Invoke-WebRequest -Uri "$baseUrl/$f" -OutFile $dest
        Write-Host "  Saved $dest ($((Get-Item $dest).Length) bytes)"
    }
}

if ($FromAdb) {
    $adb = Get-Command adb -ErrorAction SilentlyContinue
    if (-not $adb) {
        throw "adb not found in PATH. Install Android Platform-Tools or use an Android Emulator (AVD)."
    }
    $pullDir = Join-Path $RawGboardDir "adb_superpacks"
    New-Item -ItemType Directory -Force -Path $pullDir | Out-Null
    Write-Host "Attempting to pull Gboard Superpacks & HMM language packs via adb..." -ForegroundColor Cyan
    & adb shell "su -c 'tar -cf /sdcard/gboard_packs.tar /data/data/com.google.android.inputmethod.latin/files/superpacks /data/data/com.google.android.inputmethod.latin/files/hmm 2>/dev/null || true'"
    & adb pull /sdcard/gboard_packs.tar (Join-Path $pullDir "gboard_packs.tar")
    if (Test-Path (Join-Path $pullDir "gboard_packs.tar")) {
        tar -xf (Join-Path $pullDir "gboard_packs.tar") -C $pullDir
        Write-Host "Extracted Gboard packs to $pullDir" -ForegroundColor Green
        cargo run --release -p zhuyin-dict-builder -- inspect-gboard $pullDir
        cargo run --release -p zhuyin-dict-builder -- extract-gboard $pullDir --out $ExtractedDir
    }
}

if ($FromApk) {
    Write-Host "Inspecting and extracting Gboard APK: $FromApk" -ForegroundColor Cyan
    cargo run --release -p zhuyin-dict-builder -- inspect-gboard $FromApk
    cargo run --release -p zhuyin-dict-builder -- extract-gboard $FromApk --out $ExtractedDir
}

if ($Build) {
    $argsList = @(
        "run", "--release", "-p", "zhuyin-dict-builder", "--", "build",
        "--output", "data\compiled\zhuyin.bin",
        "--ext-zh", "data\dict_ext\modern_taiwan.tsv",
        "--ext-en", "data\dict_ext\english_mixed.tsv",
        "--bigrams", "data\dict_ext\taiwan_bigrams.tsv"
    )
    $wordCsv = Join-Path $ChewingDir "word.csv"
    $tsiCsv = Join-Path $ChewingDir "tsi.csv"
    if (Test-Path $wordCsv) { $argsList += @("--chewing-word", $wordCsv) }
    if (Test-Path $tsiCsv)  { $argsList += @("--chewing-tsi", $tsiCsv) }

    $gbZh = Join-Path $ExtractedDir "gboard_zhuyin.tsv"
    $gbEn = Join-Path $ExtractedDir "gboard_english.tsv"
    if (Test-Path $gbZh) { $argsList += @("--gboard-zh", $gbZh) }
    if (Test-Path $gbEn) { $argsList += @("--gboard-en", $gbEn) }

    Write-Host "Compiling mmap binary dictionary..." -ForegroundColor Cyan
    & cargo @argsList
}
