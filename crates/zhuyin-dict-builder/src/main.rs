use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use zhuyin_core::bopomofo::Syllable;
use zhuyin_core::{BinaryDict, DictBuilder};
use zip::ZipArchive;

#[derive(Parser)]
#[command(
    name = "zhuyin-dict-builder",
    about = "Gboard Superpacks / HMM Zhuyin language pack inspector, extractor, and mmap binary compiler"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect a Gboard APK or extracted Superpacks directory for zh_tw / hmm / delight5 assets
    InspectGboard {
        /// Path to Gboard APK (.apk/.zip) or extracted superpacks directory
        path: PathBuf,
    },
    /// Extract Zhuyin & English entries from Gboard Superpacks / HMM / personal dict files into TSV
    ExtractGboard {
        /// Path to Gboard APK, zip archive, HMM data file, or directory
        input: PathBuf,
        /// Output directory for extracted TSV files
        #[arg(short, long, default_value = "data/raw_gboard/extracted")]
        out: PathBuf,
    },
    /// Compile Gboard extracted TSVs, libchewing-data CSVs, and modern Taiwan extension packs into mmap zhuyin.bin
    Build {
        /// Output binary path
        #[arg(short, long, default_value = "data/compiled/zhuyin.bin")]
        output: PathBuf,
        /// Optional Gboard-extracted Chinese Zhuyin TSV (word\tweight\tzhuyin)
        #[arg(long)]
        gboard_zh: Vec<PathBuf>,
        /// Optional Gboard-extracted English TSV (word\tweight)
        #[arg(long)]
        gboard_en: Vec<PathBuf>,
        /// Optional libchewing-data word.csv
        #[arg(long)]
        chewing_word: Option<PathBuf>,
        /// Optional libchewing-data tsi.csv
        #[arg(long)]
        chewing_tsi: Option<PathBuf>,
        /// Extension Chinese Zhuyin TSV files (word\tweight\tzhuyin)
        #[arg(long)]
        ext_zh: Vec<PathBuf>,
        /// Extension English mixed-input TSV files (word\tweight)
        #[arg(long)]
        ext_en: Vec<PathBuf>,
        /// Bigram transition TSV files (prev\tcur\tweight)
        #[arg(long)]
        bigrams: Vec<PathBuf>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::InspectGboard { path } => inspect_gboard(&path),
        Commands::ExtractGboard { input, out } => extract_gboard(&input, &out),
        Commands::Build {
            output,
            gboard_zh,
            gboard_en,
            chewing_word,
            chewing_tsi,
            ext_zh,
            ext_en,
            bigrams,
        } => build_binary(
            &output,
            &gboard_zh,
            &gboard_en,
            chewing_word.as_deref(),
            chewing_tsi.as_deref(),
            &ext_zh,
            &ext_en,
            &bigrams,
        ),
    }
}

fn inspect_gboard(path: &Path) -> Result<()> {
    println!("=== Gboard Superpacks / APK Inspector ===");
    println!("Target: {}", path.display());

    let mut manifest_urls: HashSet<String> = HashSet::new();
    let mut hmm_assets: Vec<(String, u64)> = Vec::new();
    let mut delight_assets: Vec<(String, u64)> = Vec::new();
    let mut superpacks_files: Vec<(String, u64)> = Vec::new();

    if path.is_file() && is_archive(path) {
        let file = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
        let mut archive = ZipArchive::new(file)?;
        println!("Archive entries: {}", archive.len());

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_string();
            let size = entry.size();
            let lower = name.to_ascii_lowercase();

            if lower.contains("hmm") || lower.contains("zhuyin") || lower.contains("zh_tw") || lower.contains("zh-tw") {
                hmm_assets.push((name.clone(), size));
            }
            if lower.contains("delight") || lower.contains("main_en") {
                delight_assets.push((name.clone(), size));
            }
            if lower.contains("superpack") || lower.contains("manifest") {
                superpacks_files.push((name.clone(), size));
            }

            // Scan small text/json/dex/xml metadata files for gstatic Gboard Superpacks manifest URLs
            if size > 0
                && size <= 8 * 1024 * 1024
                && (lower.ends_with(".json")
                    || lower.ends_with(".xml")
                    || lower.ends_with(".txt")
                    || lower.contains("superpack")
                    || lower.ends_with(".dex"))
            {
                let mut buf = Vec::with_capacity(size as usize);
                if entry.read_to_end(&mut buf).is_ok() {
                    scan_gstatic_urls(&buf, &mut manifest_urls);
                }
            }
        }
    } else if path.is_dir() {
        walk_dir(path, &mut |p| {
            let rel = p.strip_prefix(path).unwrap_or(p).to_string_lossy().to_string();
            let size = fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let lower = rel.to_ascii_lowercase();
            if lower.contains("hmm") || lower.contains("zhuyin") || lower.contains("zh_tw") || lower.contains("zh-tw") {
                hmm_assets.push((rel.clone(), size));
            }
            if lower.contains("delight") || lower.contains("en_us") {
                delight_assets.push((rel.clone(), size));
            }
            if lower.contains("superpack") || lower.contains("manifest") {
                superpacks_files.push((rel.clone(), size));
            }
            if size <= 4 * 1024 * 1024
                && (lower.ends_with(".json") || lower.ends_with(".txt") || lower.contains("manifest"))
                && let Ok(bytes) = fs::read(p)
            {
                scan_gstatic_urls(&bytes, &mut manifest_urls);
            }
        })?;
    } else {
        anyhow::bail!("Path does not exist or is neither an archive nor a directory: {}", path.display());
    }

    println!("\n[1] Superpacks / Manifest Files ({}):", superpacks_files.len());
    for (n, s) in superpacks_files.iter().take(25) {
        println!("  - {n} ({s} bytes)");
    }

    println!("\n[2] HMM / Zhuyin / zh_TW Assets ({}):", hmm_assets.len());
    for (n, s) in hmm_assets.iter().take(40) {
        println!("  - {n} ({s} bytes)");
    }

    println!("\n[3] Delight5 / English Mixed Assets ({}):", delight_assets.len());
    for (n, s) in delight_assets.iter().take(25) {
        println!("  - {n} ({s} bytes)");
    }

    println!("\n[4] Discovered Gboard Superpacks URLs ({}):", manifest_urls.len());
    let mut urls: Vec<&String> = manifest_urls.iter().collect();
    urls.sort();
    for u in urls.iter().take(40) {
        println!("  - {u}");
    }
    Ok(())
}

fn extract_gboard(input: &Path, out_dir: &Path) -> Result<()> {
    fs::create_dir_all(out_dir)?;
    let mut zh_words: BTreeMap<(String, String), f64> = BTreeMap::new();
    let mut en_words: BTreeMap<String, f64> = BTreeMap::new();

    if input.is_file() && is_archive(input) {
        let file = File::open(input)?;
        let mut archive = ZipArchive::new(file)?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            let name = entry.name().to_ascii_lowercase();
            if entry.is_dir() || entry.size() == 0 {
                continue;
            }
            if name.ends_with(".txt") || name.ends_with(".tsv") || name.ends_with(".csv") || name.ends_with(".dict") {
                let mut buf = Vec::new();
                if entry.read_to_end(&mut buf).is_ok() {
                    extract_from_bytes(&name, &buf, &mut zh_words, &mut en_words);
                }
            } else if name.contains("zh_tw") || name.contains("zhuyin") || name.contains("hmm") {
                let mut buf = Vec::new();
                if entry.read_to_end(&mut buf).is_ok() {
                    extract_from_bytes(&name, &buf, &mut zh_words, &mut en_words);
                }
            }
        }
    } else if input.is_dir() {
        walk_dir(input, &mut |p| {
            let name = p.to_string_lossy().to_ascii_lowercase();
            if let Ok(bytes) = fs::read(p) {
                extract_from_bytes(&name, &bytes, &mut zh_words, &mut en_words);
            }
        })?;
    } else if input.is_file() {
        let bytes = fs::read(input)?;
        let name = input.to_string_lossy().to_ascii_lowercase();
        extract_from_bytes(&name, &bytes, &mut zh_words, &mut en_words);
    }

    let zh_out = out_dir.join("gboard_zhuyin.tsv");
    let mut zh_lines = String::from("# word\tweight\tzhuyin\n");
    for ((word, zhuyin), weight) in &zh_words {
        zh_lines.push_str(&format!("{word}\t{weight:.1}\t{zhuyin}\n"));
    }
    fs::write(&zh_out, zh_lines)?;

    let en_out = out_dir.join("gboard_english.tsv");
    let mut en_lines = String::from("# word\tweight\n");
    for (word, weight) in &en_words {
        en_lines.push_str(&format!("{word}\t{weight:.1}\n"));
    }
    fs::write(&en_out, en_lines)?;

    println!(
        "Extracted {} Zhuyin entries -> {}",
        zh_words.len(),
        zh_out.display()
    );
    println!(
        "Extracted {} English entries -> {}",
        en_words.len(),
        en_out.display()
    );
    Ok(())
}

/// Supports:
/// 1. Gboard Personal Dictionary export format (`# Gboard Dictionary version:1`, `shortcut\tword\tlocale`)
/// 2. Standard TSV/CSV (`word\tweight\tzhuyin` or `zhuyin\tword\tweight`)
/// 3. Binary Gboard HMM / Superpacks UTF-8 token scanning for embedded CJK+Bopomofo pairs
fn extract_from_bytes(
    name: &str,
    bytes: &[u8],
    zh_words: &mut BTreeMap<(String, String), f64>,
    en_words: &mut BTreeMap<String, f64>,
) {
    if let Ok(text) = std::str::from_utf8(bytes) {
        let is_gboard_personal = text.lines().next().is_some_and(|l| l.contains("Gboard Dictionary"));
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = if line.contains('\t') {
                line.split('\t').collect()
            } else if line.contains(',') {
                line.split(',').collect()
            } else {
                continue;
            };

            if is_gboard_personal && cols.len() >= 2 {
                let shortcut = cols[0].trim();
                let word = cols[1].trim();
                let locale = cols.get(2).copied().unwrap_or("").trim();
                if locale.starts_with("zh") || contains_cjk(word) {
                    if let Some(syls) = Syllable::parse_sequence(shortcut, true) {
                        let norm = format_syllables(&syls);
                        zh_words.insert((word.to_string(), norm), 8000.0);
                    }
                } else if word.is_ascii() && word.len() >= 2 {
                    en_words.insert(word.to_string(), 5000.0);
                }
                continue;
            }

            if cols.len() >= 3 {
                // Try (word, weight, zhuyin)
                if contains_cjk(cols[0]) && let Some(syls) = Syllable::parse_sequence(cols[2], true) {
                    let w = cols[1].trim().parse::<f64>().unwrap_or(500.0);
                    zh_words.insert((cols[0].trim().to_string(), format_syllables(&syls)), w);
                    continue;
                }
                // Try (zhuyin, word, weight)
                if contains_cjk(cols[1]) && let Some(syls) = Syllable::parse_sequence(cols[0], true) {
                    let w = cols[2].trim().parse::<f64>().unwrap_or(500.0);
                    zh_words.insert((cols[1].trim().to_string(), format_syllables(&syls)), w);
                    continue;
                }
            } else if cols.len() == 2 && name.contains("en") {
                let word = cols[0].trim();
                if word.is_ascii() && word.len() >= 2 && word.chars().all(|c| c.is_ascii_alphabetic() || c == '\'' || c == '-') {
                    let w = cols[1].trim().parse::<f64>().unwrap_or(500.0);
                    en_words.insert(word.to_string(), w);
                }
            }
        }
        return;
    }

    // Binary HMM / Delight5 stream fallback: scan for valid UTF-8 chunks containing adjacent CJK + Bopomofo runs
    let lossy = String::from_utf8_lossy(bytes);
    for token in lossy.split(|c: char| c == '\0' || c == '\n' || c == '\r') {
        let parts: Vec<&str> = token.split('\t').collect();
        if parts.len() >= 2 && contains_cjk(parts[0]) && let Some(syls) = Syllable::parse_sequence(parts[1], true) {
            let w = parts.get(2).and_then(|s| s.parse::<f64>().ok()).unwrap_or(1000.0);
            zh_words.insert((parts[0].trim().to_string(), format_syllables(&syls)), w);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_binary(
    output: &Path,
    gboard_zh: &[PathBuf],
    gboard_en: &[PathBuf],
    chewing_word: Option<&Path>,
    chewing_tsi: Option<&Path>,
    ext_zh: &[PathBuf],
    ext_en: &[PathBuf],
    bigrams: &[PathBuf],
) -> Result<()> {
    let mut builder = DictBuilder::new();
    let mut total_zh = 0usize;
    let mut total_en = 0usize;
    let mut total_bg = 0usize;

    if let Some(p) = chewing_word {
        let n = load_chewing_csv(&mut builder, p, 1.0, true)?;
        println!("Loaded libchewing word.csv ({n} entries) from {}", p.display());
        total_zh += n;
    }

    if let Some(p) = chewing_tsi {
        let n = load_chewing_csv(&mut builder, p, 1.0, false)?;
        println!("Loaded libchewing tsi.csv ({n} entries) from {}", p.display());
        total_zh += n;
    }

    // Gboard extracted Zhuyin entries get priority boost over base open lexicon
    for p in gboard_zh {
        let n = load_zh_tsv(&mut builder, p, 1.4)?;
        println!("Loaded Gboard Zhuyin TSV ({n} entries) from {}", p.display());
        total_zh += n;
    }

    for p in ext_zh {
        let n = load_zh_tsv(&mut builder, p, 1.0)?;
        println!("Loaded extension Zhuyin TSV ({n} entries) from {}", p.display());
        total_zh += n;
    }

    for p in gboard_en {
        let n = load_en_tsv(&mut builder, p, 1.2)?;
        println!("Loaded Gboard English TSV ({n} entries) from {}", p.display());
        total_en += n;
    }

    for p in ext_en {
        let n = load_en_tsv(&mut builder, p, 1.0)?;
        println!("Loaded extension English TSV ({n} entries) from {}", p.display());
        total_en += n;
    }

    for p in bigrams {
        let n = load_bigram_tsv(&mut builder, p)?;
        println!("Loaded Bigram TSV ({n} entries) from {}", p.display());
        total_bg += n;
    }

    println!(
        "Compiling mmap binary dictionary (zh inputs={total_zh}, en inputs={total_en}, bigrams={total_bg})..."
    );
    builder.write_to_file(output)?;

    // Verify round-trip mmap load immediately
    let verified = BinaryDict::open_mmap(output)?;
    let size_kb = fs::metadata(output)?.len() as f64 / 1024.0;
    println!(
        "SUCCESS: Wrote {} ({:.1} KB) — {} Zhuyin entries, {} English words, {} bigrams.",
        output.display(),
        size_kb,
        verified.entry_count(),
        verified.english_count(),
        verified.bigram_count()
    );
    Ok(())
}

/// Parse libchewing-data CSV format: `詞彙,權重,注音1 注音2 ...`
/// When `positional_rank_fallback` is true (for `word.csv` where frequencies are 0 and order encodes rank),
/// earlier characters under the same syllable receive smoothly decaying baseline weights.
fn load_chewing_csv(
    builder: &mut DictBuilder,
    path: &Path,
    scale: f64,
    positional_rank_fallback: bool,
) -> Result<usize> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut count = 0usize;
    let mut per_syl_rank: std::collections::HashMap<String, usize> = std::collections::HashMap::new();

    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.splitn(3, ',');
        let Some(word) = parts.next().map(str::trim) else {
            continue;
        };
        let Some(freq_str) = parts.next().map(str::trim) else {
            continue;
        };
        let Some(zhuyin_str) = parts.next().map(str::trim) else {
            continue;
        };
        if word.is_empty() || zhuyin_str.is_empty() || is_pure_bopomofo_or_tone(word) {
            continue;
        }
        let raw_freq = freq_str.parse::<f64>().unwrap_or(0.0);
        let weight = if positional_rank_fallback && raw_freq <= 0.0 {
            let rank = per_syl_rank.entry(zhuyin_str.to_string()).or_insert(0);
            let w = (250.0 / (1.0 + (*rank as f64) * 0.7)).max(1.0);
            *rank += 1;
            w * scale
        } else {
            raw_freq.max(1.0) * scale
        };
        if let Some(syls) = Syllable::parse_sequence(zhuyin_str, true)
            && syls.len() == word.chars().count()
        {
            builder.add_word(word, syls, weight);
            count += 1;
        }
    }
    Ok(count)
}

fn is_pure_bopomofo_or_tone(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|c| {
            ('\u{3105}'..='\u{312F}').contains(&c) || matches!(c, 'ˊ' | 'ˇ' | 'ˋ' | '˙')
        })
}

/// Parse TSV format: `word\tweight\tzhuyin`
fn load_zh_tsv(builder: &mut DictBuilder, path: &Path, scale: f64) -> Result<usize> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut count = 0usize;

    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 3 {
            continue;
        }
        let word = cols[0].trim();
        let weight = cols[1].trim().parse::<f64>().unwrap_or(1000.0).max(1.0) * scale;
        let zhuyin = cols[2].trim();
        if let Some(syls) = Syllable::parse_sequence(zhuyin, true) {
            builder.add_word(word, syls, weight);
            count += 1;
        }
    }
    Ok(count)
}

/// Parse English TSV format: `word\tweight`
fn load_en_tsv(builder: &mut DictBuilder, path: &Path, scale: f64) -> Result<usize> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut count = 0usize;

    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        let word = cols[0].trim();
        let weight = cols
            .get(1)
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(1000.0)
            .max(1.0)
            * scale;
        if !word.is_empty() && word.is_ascii() {
            builder.add_english(word, weight);
            count += 1;
        }
    }
    Ok(count)
}

/// Parse Bigram TSV format: `prev_word\tcur_word\tweight`
fn load_bigram_tsv(builder: &mut DictBuilder, path: &Path) -> Result<usize> {
    let file = File::open(path).with_context(|| format!("Cannot open {}", path.display()))?;
    let reader = BufReader::new(file);
    let mut count = 0usize;

    for line in reader.lines() {
        let line = line?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 3 {
            continue;
        }
        let prev = cols[0].trim();
        let cur = cols[1].trim();
        let weight = cols[2].trim().parse::<f64>().unwrap_or(100.0).max(1.0);
        builder.add_bigram(prev, cur, weight);
        count += 1;
    }
    Ok(count)
}

fn scan_gstatic_urls(bytes: &[u8], out: &mut HashSet<String>) {
    let needle = b"https://";
    let mut i = 0;
    while i + needle.len() < bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let mut end = i + needle.len();
            while end < bytes.len()
                && bytes[end].is_ascii_graphic()
                && !matches!(bytes[end], b'"' | b'\'' | b'<' | b'>' | b')' | b']' | b'\\')
            {
                end += 1;
            }
            if let Ok(url) = std::str::from_utf8(&bytes[i..end])
                && (url.contains("gstatic.com/android/keyboard")
                    || url.contains("dl.google.com/android/keyboard")
                    || url.contains("superpacks"))
            {
                out.insert(url.to_string());
            }
            i = end;
        } else {
            i += 1;
        }
    }
}

fn walk_dir(dir: &Path, cb: &mut impl FnMut(&Path)) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            walk_dir(&p, cb)?;
        } else {
            cb(&p);
        }
    }
    Ok(())
}

fn is_archive(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "apk" | "zip" | "xapk" | "apks"))
}

fn contains_cjk(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn format_syllables(syls: &[Syllable]) -> String {
    syls.iter()
        .map(|s| s.to_zhuyin_string())
        .collect::<Vec<_>>()
        .join(" ")
}
