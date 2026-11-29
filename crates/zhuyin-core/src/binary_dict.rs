use crate::bopomofo::Syllable;
use memmap2::Mmap;
use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use thiserror::Error;

const MAGIC: &[u8; 4] = b"GZHY";
const FORMAT_VERSION: u32 = 1;
const HEADER_SIZE: usize = 64;
const ENTRY_SIZE: usize = 16;
const INDEX_REC_SIZE: usize = 12;
const ENG_REC_SIZE: usize = 12;
const BIGRAM_REC_SIZE: usize = 12;

#[derive(Debug, Error)]
pub enum DictError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid dictionary header or version")]
    InvalidFormat,
    #[error("corrupted dictionary bounds")]
    CorruptedBounds,
}

#[derive(Debug, Clone)]
pub struct DictEntryView<'a> {
    pub word: &'a str,
    pub syllables: Vec<Syllable>,
    pub log_prob: f32,
}

#[derive(Debug, Clone)]
pub struct EnglishEntryView<'a> {
    pub word: &'a str,
    pub log_prob: f32,
}

#[derive(Debug)]
enum BackingStorage {
    Mmap(Mmap),
    Owned(Vec<u8>),
}

impl BackingStorage {
    fn as_slice(&self) -> &[u8] {
        match self {
            Self::Mmap(m) => m.as_ref(),
            Self::Owned(v) => v.as_slice(),
        }
    }
}

#[derive(Debug)]
struct Header {
    entry_count: u32,
    full_count: u32,
    toneless_count: u32,
    abbrev_count: u32,
    eng_count: u32,
    bigram_count: u32,
    entries_offset: usize,
    full_offset: usize,
    toneless_offset: usize,
    abbrev_offset: usize,
    eng_offset: usize,
    bigram_offset: usize,
    syl_pool_offset: usize,
    str_pool_offset: usize,
}

/// Zero-copy memory-mapped binary dictionary supporting:
/// 1. Exact tone-bearing syllable sequence lookup
/// 2. Toneless syllable sequence lookup (with optional per-syllable tone filtering)
/// 3. Abbreviated first-symbol (簡拼) lookup
/// 4. English mixed-input prefix/exact lookup
/// 5. Bigram word transition log-probability lookup
#[derive(Debug)]
pub struct BinaryDict {
    storage: BackingStorage,
    header: Header,
}

impl BinaryDict {
    pub fn open_mmap<P: AsRef<Path>>(path: P) -> Result<Self, DictError> {
        let file = File::open(path)?;
        // SAFETY: the compiled dictionary file is opened read-only and treated as immutable.
        let mmap = unsafe { Mmap::map(&file)? };
        Self::from_storage(BackingStorage::Mmap(mmap))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, DictError> {
        Self::from_storage(BackingStorage::Owned(bytes))
    }

    fn from_storage(storage: BackingStorage) -> Result<Self, DictError> {
        let buf = storage.as_slice();
        if buf.len() < HEADER_SIZE || &buf[0..4] != MAGIC {
            return Err(DictError::InvalidFormat);
        }
        let version = read_u32(buf, 4);
        if version != FORMAT_VERSION {
            return Err(DictError::InvalidFormat);
        }

        let header = Header {
            entry_count: read_u32(buf, 8),
            full_count: read_u32(buf, 12),
            toneless_count: read_u32(buf, 16),
            abbrev_count: read_u32(buf, 20),
            eng_count: read_u32(buf, 24),
            bigram_count: read_u32(buf, 28),
            entries_offset: read_u32(buf, 32) as usize,
            full_offset: read_u32(buf, 36) as usize,
            toneless_offset: read_u32(buf, 40) as usize,
            abbrev_offset: read_u32(buf, 44) as usize,
            eng_offset: read_u32(buf, 48) as usize,
            bigram_offset: read_u32(buf, 52) as usize,
            syl_pool_offset: read_u32(buf, 56) as usize,
            str_pool_offset: read_u32(buf, 60) as usize,
        };

        let required_min = header
            .str_pool_offset
            .max(header.entries_offset + header.entry_count as usize * ENTRY_SIZE)
            .max(header.full_offset + header.full_count as usize * INDEX_REC_SIZE)
            .max(header.toneless_offset + header.toneless_count as usize * INDEX_REC_SIZE)
            .max(header.abbrev_offset + header.abbrev_count as usize * INDEX_REC_SIZE)
            .max(header.eng_offset + header.eng_count as usize * ENG_REC_SIZE)
            .max(header.bigram_offset + header.bigram_count as usize * BIGRAM_REC_SIZE);

        if required_min > buf.len() {
            return Err(DictError::CorruptedBounds);
        }

        Ok(Self { storage, header })
    }

    pub fn entry_count(&self) -> usize {
        self.header.entry_count as usize
    }

    pub fn english_count(&self) -> usize {
        self.header.eng_count as usize
    }

    pub fn bigram_count(&self) -> usize {
        self.header.bigram_count as usize
    }

    fn get_entry(&self, idx: u32) -> Option<DictEntryView<'_>> {
        if idx >= self.header.entry_count {
            return None;
        }
        let buf = self.storage.as_slice();
        let off = self.header.entries_offset + idx as usize * ENTRY_SIZE;
        let word_off = read_u32(buf, off) as usize;
        let word_len = read_u16(buf, off + 4) as usize;
        let syl_len = read_u16(buf, off + 6) as usize;
        let syl_off = read_u32(buf, off + 8) as usize;
        let log_prob = f32::from_le_bytes(buf[off + 12..off + 16].try_into().ok()?);

        let str_start = self.header.str_pool_offset + word_off;
        let str_end = str_start + word_len;
        let word = std::str::from_utf8(buf.get(str_start..str_end)?).ok()?;

        let syl_byte_start = self.header.syl_pool_offset + syl_off * 2;
        let syl_byte_end = syl_byte_start + syl_len * 2;
        let syl_bytes = buf.get(syl_byte_start..syl_byte_end)?;
        let mut syllables = Vec::with_capacity(syl_len);
        for chunk in syl_bytes.chunks_exact(2) {
            syllables.push(Syllable::from_raw(u16::from_le_bytes([chunk[0], chunk[1]])));
        }

        Some(DictEntryView {
            word,
            syllables,
            log_prob,
        })
    }

    /// Look up entries matching `query_syllables` (each syllable may have `Tone::Unspecified` or an explicit tone).
    pub fn lookup_syllables(
        &self,
        query_syllables: &[Syllable],
        limit: usize,
    ) -> Vec<DictEntryView<'_>> {
        if query_syllables.is_empty() || limit == 0 {
            return Vec::new();
        }
        let all_toned = query_syllables
            .iter()
            .all(|s| s.tone() != crate::bopomofo::Tone::Unspecified);

        let (table_off, table_cnt, key_hash) = if all_toned {
            (
                self.header.full_offset,
                self.header.full_count as usize,
                hash_full_syllables(query_syllables),
            )
        } else {
            (
                self.header.toneless_offset,
                self.header.toneless_count as usize,
                hash_toneless_syllables(query_syllables),
            )
        };

        let mut results = Vec::new();
        for entry_idx in self.scan_index(table_off, table_cnt, key_hash) {
            if let Some(entry) = self.get_entry(entry_idx)
                && entry.syllables.len() == query_syllables.len()
                && entry
                    .syllables
                    .iter()
                    .zip(query_syllables.iter())
                    .all(|(dict_s, q_s)| dict_s.matches_query(*q_s))
            {
                results.push(entry);
                if results.len() >= limit {
                    break;
                }
            }
        }
        results
    }

    /// Look up multi-character or single-character words by abbreviated first-symbol IDs (簡拼, e.g. `ㄉㄐㄏ`).
    pub fn lookup_abbrev(&self, first_symbols: &[u8], limit: usize) -> Vec<DictEntryView<'_>> {
        if first_symbols.is_empty() || limit == 0 {
            return Vec::new();
        }
        let key_hash = hash_abbrev(first_symbols);
        let mut results = Vec::new();
        for entry_idx in self.scan_index(
            self.header.abbrev_offset,
            self.header.abbrev_count as usize,
            key_hash,
        ) {
            if let Some(entry) = self.get_entry(entry_idx)
                && entry.syllables.len() == first_symbols.len()
                && entry
                    .syllables
                    .iter()
                    .zip(first_symbols.iter())
                    .all(|(s, &id)| s.first_symbol_id() == id)
            {
                results.push(entry);
                if results.len() >= limit {
                    break;
                }
            }
        }
        results
    }

    /// Look up English words matching `prefix` (case-insensitive) for seamless Chinese-English mixed input.
    pub fn lookup_english_prefix(&self, prefix: &str, limit: usize) -> Vec<EnglishEntryView<'_>> {
        let count = self.header.eng_count as usize;
        if prefix.is_empty() || count == 0 || limit == 0 {
            return Vec::new();
        }
        let lower = prefix.to_ascii_lowercase();
        let buf = self.storage.as_slice();

        // Binary search first entry >= lower (entries are sorted lexicographically by lowercase word).
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let w = self.get_english_word(buf, mid).unwrap_or("");
            if cmp_ascii_lower(w, &lower).is_lt() {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }

        let mut matches = Vec::new();
        let mut idx = lo;
        while idx < count {
            if let Some(entry) = self.get_english_entry(buf, idx) {
                if starts_with_ascii_ignore_case(entry.word, &lower) {
                    matches.push(entry);
                    if matches.len() >= 64 {
                        break;
                    }
                } else {
                    break;
                }
            }
            idx += 1;
        }

        // Rank exact match first, then shorter/higher-frequency words
        matches.sort_by(|a, b| {
            let a_exact = a.word.eq_ignore_ascii_case(&lower);
            let b_exact = b.word.eq_ignore_ascii_case(&lower);
            b_exact
                .cmp(&a_exact)
                .then_with(|| b.log_prob.total_cmp(&a.log_prob))
                .then_with(|| a.word.len().cmp(&b.word.len()))
        });
        matches.truncate(limit);
        matches
    }

    /// Reverse-lookup the most common Zhuyin reading for a Chinese word or phrase.
    /// First checks exact multi-character entries; if absent, falls back to concatenating
    /// the highest-frequency single-character readings for every character in `word`.
    pub fn lookup_word_reading(&self, word: &str) -> Option<Vec<Syllable>> {
        let word = word.trim();
        if word.is_empty() {
            return None;
        }
        let buf = self.storage.as_slice();
        let target_bytes = word.as_bytes();
        let chars: Vec<char> = word.chars().collect();
        let mut exact_best: Option<(f32, u32)> = None;
        let mut char_best: Vec<Option<(f32, u16)>> = vec![None; chars.len()];
        let mut char_utf8: Vec<[u8; 4]> = Vec::with_capacity(chars.len());
        let mut char_lens: Vec<usize> = Vec::with_capacity(chars.len());
        for &ch in &chars {
            let mut b = [0u8; 4];
            let len = ch.encode_utf8(&mut b).len();
            char_utf8.push(b);
            char_lens.push(len);
        }

        for idx in 0..self.header.entry_count {
            let off = self.header.entries_offset + idx as usize * ENTRY_SIZE;
            let word_off = read_u32(buf, off) as usize;
            let word_len = read_u16(buf, off + 4) as usize;
            let str_start = self.header.str_pool_offset + word_off;
            let Some(entry_bytes) = buf.get(str_start..str_start + word_len) else {
                continue;
            };

            if entry_bytes == target_bytes {
                let log_prob = f32::from_le_bytes(buf[off + 12..off + 16].try_into().ok()?);
                if exact_best.is_none_or(|(best_lp, _)| log_prob > best_lp) {
                    exact_best = Some((log_prob, idx));
                }
            } else if chars.len() > 1 {
                let syl_len = read_u16(buf, off + 6) as usize;
                if syl_len == 1 {
                    for i in 0..chars.len() {
                        if word_len == char_lens[i] && entry_bytes == &char_utf8[i][..char_lens[i]] {
                            let log_prob =
                                f32::from_le_bytes(buf[off + 12..off + 16].try_into().ok()?);
                            if char_best[i].is_none_or(|(best_lp, _)| log_prob > best_lp) {
                                let syl_off = read_u32(buf, off + 8) as usize;
                                let syl_byte_start = self.header.syl_pool_offset + syl_off * 2;
                                if let Some(raw_bytes) = buf.get(syl_byte_start..syl_byte_start + 2) {
                                    let raw = u16::from_le_bytes([raw_bytes[0], raw_bytes[1]]);
                                    char_best[i] = Some((log_prob, raw));
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some((_, best_idx)) = exact_best {
            return self.get_entry(best_idx).map(|e| e.syllables);
        }

        if chars.len() > 1 && char_best.iter().all(|c| c.is_some()) {
            let syls: Vec<Syllable> = char_best
                .into_iter()
                .filter_map(|opt| opt.map(|(_, raw)| Syllable::from_raw(raw)))
                .collect();
            if syls.len() == chars.len() {
                return Some(syls);
            }
        }

        None
    }

    /// Look up bigram transition log-probability P(cur | prev).
    pub fn lookup_bigram(&self, prev_word: &str, cur_word: &str) -> Option<f32> {
        let count = self.header.bigram_count as usize;
        if count == 0 {
            return None;
        }
        let target = hash_bigram(prev_word, cur_word);
        let buf = self.storage.as_slice();
        let base = self.header.bigram_offset;

        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let off = base + mid * BIGRAM_REC_SIZE;
            let h = read_u64(buf, off);
            if h < target {
                lo = mid + 1;
            } else if h > target {
                hi = mid;
            } else {
                return Some(f32::from_le_bytes(buf[off + 8..off + 12].try_into().ok()?));
            }
        }
        None
    }

    fn get_english_word<'a>(&self, buf: &'a [u8], idx: usize) -> Option<&'a str> {
        let off = self.header.eng_offset + idx * ENG_REC_SIZE;
        let word_off = read_u32(buf, off) as usize;
        let word_len = read_u32(buf, off + 4) as usize;
        let start = self.header.str_pool_offset + word_off;
        std::str::from_utf8(buf.get(start..start + word_len)?).ok()
    }

    fn get_english_entry<'a>(&self, buf: &'a [u8], idx: usize) -> Option<EnglishEntryView<'a>> {
        let off = self.header.eng_offset + idx * ENG_REC_SIZE;
        let word_off = read_u32(buf, off) as usize;
        let word_len = read_u32(buf, off + 4) as usize;
        let log_prob = f32::from_le_bytes(buf[off + 8..off + 12].try_into().ok()?);
        let start = self.header.str_pool_offset + word_off;
        let word = std::str::from_utf8(buf.get(start..start + word_len)?).ok()?;
        Some(EnglishEntryView { word, log_prob })
    }

    fn scan_index(&self, base_offset: usize, count: usize, target_hash: u64) -> Vec<u32> {
        if count == 0 {
            return Vec::new();
        }
        let buf = self.storage.as_slice();
        let mut lo = 0usize;
        let mut hi = count;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let h = read_u64(buf, base_offset + mid * INDEX_REC_SIZE);
            if h < target_hash {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        let mut out = Vec::new();
        let mut i = lo;
        while i < count {
            let off = base_offset + i * INDEX_REC_SIZE;
            if read_u64(buf, off) != target_hash {
                break;
            }
            out.push(read_u32(buf, off + 8));
            i += 1;
        }
        out
    }
}

/// Builder to compile dictionaries, frequencies, English mixed words, and bigrams into `GZHY` binary format.
#[derive(Default)]
pub struct DictBuilder {
    /// Keyed by `(word, syllables)` -> max frequency weight
    entries: HashMap<(String, Vec<Syllable>), f64>,
    /// English words keyed by lowercase form -> `(canonical_display, weight)`
    english: HashMap<String, (String, f64)>,
    /// Bigrams keyed by `(prev_word, cur_word)` -> count/weight
    bigrams: HashMap<(String, String), f64>,
}

impl DictBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_word(&mut self, word: impl Into<String>, syllables: Vec<Syllable>, weight: f64) {
        let word = word.into();
        if word.is_empty() || syllables.is_empty() {
            return;
        }
        let weight = weight.max(1.0);
        let entry = self.entries.entry((word, syllables)).or_insert(0.0);
        if weight > *entry {
            *entry = weight;
        }
    }

    pub fn add_english(&mut self, display_word: impl Into<String>, weight: f64) {
        let display = display_word.into();
        if display.is_empty() || !display.is_ascii() {
            return;
        }
        let lower = display.to_ascii_lowercase();
        let weight = weight.max(1.0);
        match self.english.get_mut(&lower) {
            Some((existing_disp, existing_w)) => {
                if weight > *existing_w {
                    *existing_disp = display;
                    *existing_w = weight;
                }
            }
            None => {
                self.english.insert(lower, (display, weight));
            }
        }
    }

    pub fn add_bigram(&mut self, prev: impl Into<String>, cur: impl Into<String>, weight: f64) {
        let prev = prev.into();
        let cur = cur.into();
        if prev.is_empty() || cur.is_empty() {
            return;
        }
        let entry = self.bigrams.entry((prev, cur)).or_insert(0.0);
        *entry += weight.max(1.0);
    }

    pub fn build_bytes(&self) -> Vec<u8> {
        let total_weight: f64 = self.entries.values().sum::<f64>().max(1.0);

        struct RawEntry {
            word: String,
            syllables: Vec<Syllable>,
            log_prob: f32,
        }

        let mut raw_entries: Vec<RawEntry> = self
            .entries
            .iter()
            .map(|((w, syls), &wt)| {
                // Smooth unigram log probability with mild length bonus handled in decoder
                let log_prob = ((wt + 0.5) / (total_weight + 100.0)).ln() as f32;
                RawEntry {
                    word: w.clone(),
                    syllables: syls.clone(),
                    log_prob,
                }
            })
            .collect();

        // Sort deterministically by descending probability so indices naturally favor high-frequency words
        raw_entries.sort_by(|a, b| {
            b.log_prob
                .total_cmp(&a.log_prob)
                .then_with(|| a.word.cmp(&b.word))
        });

        let mut str_pool: Vec<u8> = Vec::new();
        let mut str_offsets: HashMap<String, (u32, u16)> = HashMap::new();
        let mut syl_pool: Vec<u16> = Vec::new();

        let mut entry_records: Vec<[u8; ENTRY_SIZE]> = Vec::with_capacity(raw_entries.len());
        let mut full_index: Vec<(u64, u32, f32)> = Vec::with_capacity(raw_entries.len());
        let mut toneless_index: Vec<(u64, u32, f32)> = Vec::with_capacity(raw_entries.len());
        let mut abbrev_buckets: HashMap<u64, Vec<(u32, f32)>> = HashMap::new();

        for (idx, e) in raw_entries.iter().enumerate() {
            let entry_idx = idx as u32;
            let (word_off, word_len) = intern_string(&mut str_pool, &mut str_offsets, &e.word);
            let syl_off = syl_pool.len() as u32;
            for &s in &e.syllables {
                syl_pool.push(s.raw());
            }

            let mut rec = [0u8; ENTRY_SIZE];
            rec[0..4].copy_from_slice(&word_off.to_le_bytes());
            rec[4..6].copy_from_slice(&word_len.to_le_bytes());
            rec[6..8].copy_from_slice(&(e.syllables.len() as u16).to_le_bytes());
            rec[8..12].copy_from_slice(&syl_off.to_le_bytes());
            rec[12..16].copy_from_slice(&e.log_prob.to_le_bytes());
            entry_records.push(rec);

            full_index.push((hash_full_syllables(&e.syllables), entry_idx, e.log_prob));
            toneless_index.push((hash_toneless_syllables(&e.syllables), entry_idx, e.log_prob));

            // Index abbreviated first-symbol sequences for multi-syllable words (2..=6 chars) and top single chars
            if e.syllables.len() <= 6 {
                let abbr: Vec<u8> = e.syllables.iter().map(|s| s.first_symbol_id()).collect();
                let h = hash_abbrev(&abbr);
                let bucket = abbrev_buckets.entry(h).or_default();
                let max_bucket = if e.syllables.len() == 1 { 24 } else { 32 };
                if bucket.len() < max_bucket {
                    bucket.push((entry_idx, e.log_prob));
                }
            }
        }

        full_index.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.total_cmp(&a.2)));
        toneless_index.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.total_cmp(&a.2)));

        let mut abbrev_index: Vec<(u64, u32, f32)> = Vec::new();
        for (h, bucket) in abbrev_buckets {
            for (idx, lp) in bucket {
                abbrev_index.push((h, idx, lp));
            }
        }
        abbrev_index.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.total_cmp(&a.2)));

        // English sorted lexicographically by lowercase key
        let total_eng_weight: f64 = self.english.values().map(|(_, w)| *w).sum::<f64>().max(1.0);
        let mut eng_list: Vec<(&String, &(String, f64))> = self.english.iter().collect();
        eng_list.sort_by(|a, b| a.0.cmp(b.0));

        let mut eng_records: Vec<[u8; ENG_REC_SIZE]> = Vec::with_capacity(eng_list.len());
        for (_, (display, weight)) in eng_list {
            let (word_off, word_len) = intern_string(&mut str_pool, &mut str_offsets, display);
            let lp = ((weight + 1.0) / (total_eng_weight + 100.0)).ln() as f32;
            let mut rec = [0u8; ENG_REC_SIZE];
            rec[0..4].copy_from_slice(&word_off.to_le_bytes());
            rec[4..8].copy_from_slice(&(word_len as u32).to_le_bytes());
            rec[8..12].copy_from_slice(&lp.to_le_bytes());
            eng_records.push(rec);
        }

        // Bigrams: compute P(cur | prev)
        let mut prev_totals: HashMap<&str, f64> = HashMap::new();
        for ((prev, _), &w) in &self.bigrams {
            *prev_totals.entry(prev.as_str()).or_insert(0.0) += w;
        }
        let mut bigram_recs: Vec<(u64, f32)> = self
            .bigrams
            .iter()
            .map(|((prev, cur), &w)| {
                let denom = prev_totals.get(prev.as_str()).copied().unwrap_or(w).max(1.0);
                // Positive boost log-ratio relative to uniform baseline
                let lp = ((w + 0.5) / (denom + 5.0)).ln() as f32;
                (hash_bigram(prev, cur), lp)
            })
            .collect();
        bigram_recs.sort_by_key(|&(h, _)| h);
        bigram_recs.dedup_by_key(|r| r.0);

        // Compute section offsets
        let entries_offset = HEADER_SIZE;
        let full_offset = entries_offset + entry_records.len() * ENTRY_SIZE;
        let toneless_offset = full_offset + full_index.len() * INDEX_REC_SIZE;
        let abbrev_offset = toneless_offset + toneless_index.len() * INDEX_REC_SIZE;
        let eng_offset = abbrev_offset + abbrev_index.len() * INDEX_REC_SIZE;
        let bigram_offset = eng_offset + eng_records.len() * ENG_REC_SIZE;
        let syl_pool_offset = bigram_offset + bigram_recs.len() * BIGRAM_REC_SIZE;
        let str_pool_offset = syl_pool_offset + syl_pool.len() * 2;
        let total_size = str_pool_offset + str_pool.len();

        let mut out = Vec::with_capacity(total_size);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(entry_records.len() as u32).to_le_bytes());
        out.extend_from_slice(&(full_index.len() as u32).to_le_bytes());
        out.extend_from_slice(&(toneless_index.len() as u32).to_le_bytes());
        out.extend_from_slice(&(abbrev_index.len() as u32).to_le_bytes());
        out.extend_from_slice(&(eng_records.len() as u32).to_le_bytes());
        out.extend_from_slice(&(bigram_recs.len() as u32).to_le_bytes());
        out.extend_from_slice(&(entries_offset as u32).to_le_bytes());
        out.extend_from_slice(&(full_offset as u32).to_le_bytes());
        out.extend_from_slice(&(toneless_offset as u32).to_le_bytes());
        out.extend_from_slice(&(abbrev_offset as u32).to_le_bytes());
        out.extend_from_slice(&(eng_offset as u32).to_le_bytes());
        out.extend_from_slice(&(bigram_offset as u32).to_le_bytes());
        out.extend_from_slice(&(syl_pool_offset as u32).to_le_bytes());
        out.extend_from_slice(&(str_pool_offset as u32).to_le_bytes());
        debug_assert_eq!(out.len(), HEADER_SIZE);

        for rec in &entry_records {
            out.extend_from_slice(rec);
        }
        for &(h, idx, _) in &full_index {
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&idx.to_le_bytes());
        }
        for &(h, idx, _) in &toneless_index {
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&idx.to_le_bytes());
        }
        for &(h, idx, _) in &abbrev_index {
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&idx.to_le_bytes());
        }
        for rec in &eng_records {
            out.extend_from_slice(rec);
        }
        for &(h, lp) in &bigram_recs {
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&lp.to_le_bytes());
        }
        for &s in &syl_pool {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out.extend_from_slice(&str_pool);
        out
    }

    pub fn write_to_file<P: AsRef<Path>>(&self, path: P) -> Result<(), DictError> {
        let bytes = self.build_bytes();
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, bytes)?;
        Ok(())
    }
}

fn intern_string(
    pool: &mut Vec<u8>,
    map: &mut HashMap<String, (u32, u16)>,
    s: &str,
) -> (u32, u16) {
    if let Some(&loc) = map.get(s) {
        return loc;
    }
    let off = pool.len() as u32;
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    pool.extend_from_slice(&bytes[..len as usize]);
    map.insert(s.to_string(), (off, len));
    (off, len)
}

const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

#[inline]
fn fnv_step(mut h: u64, byte: u8) -> u64 {
    h ^= byte as u64;
    h.wrapping_mul(FNV_PRIME)
}

pub fn hash_full_syllables(syls: &[Syllable]) -> u64 {
    let mut h = FNV_OFFSET;
    for s in syls {
        for b in s.raw().to_le_bytes() {
            h = fnv_step(h, b);
        }
    }
    h
}

pub fn hash_toneless_syllables(syls: &[Syllable]) -> u64 {
    let mut h = FNV_OFFSET;
    for s in syls {
        for b in s.toneless_key().to_le_bytes() {
            h = fnv_step(h, b);
        }
    }
    h
}

pub fn hash_abbrev(ids: &[u8]) -> u64 {
    let mut h = FNV_OFFSET;
    for &id in ids {
        h = fnv_step(h, id);
    }
    h
}

pub fn hash_bigram(prev: &str, cur: &str) -> u64 {
    let mut h = FNV_OFFSET;
    for &b in prev.as_bytes() {
        h = fnv_step(h, b);
    }
    h = fnv_step(h, 0x1F);
    for &b in cur.as_bytes() {
        h = fnv_step(h, b);
    }
    h
}

#[inline]
fn read_u16(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

fn cmp_ascii_lower(word: &str, lower_target: &str) -> std::cmp::Ordering {
    for (a, b) in word.bytes().zip(lower_target.bytes()) {
        let al = a.to_ascii_lowercase();
        match al.cmp(&b) {
            std::cmp::Ordering::Equal => continue,
            ord => return ord,
        }
    }
    word.len().cmp(&lower_target.len())
}

fn starts_with_ascii_ignore_case(word: &str, lower_prefix: &str) -> bool {
    if word.len() < lower_prefix.len() {
        return false;
    }
    word.bytes()
        .zip(lower_prefix.bytes())
        .all(|(a, b)| a.to_ascii_lowercase() == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bopomofo::Initial;

    #[test]
    fn roundtrip_dict_lookup() {
        let mut b = DictBuilder::new();
        b.add_word(
            "大家好",
            Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ ㄏㄠˇ", true).unwrap(),
            5000.0,
        );
        b.add_word(
            "大家",
            Syllable::parse_sequence("ㄉㄚˋ ㄐㄧㄚ", true).unwrap(),
            10000.0,
        );
        b.add_english("Google", 8000.0);
        b.add_english("LINE", 9000.0);
        b.add_bigram("大家", "好", 200.0);

        let dict = BinaryDict::from_bytes(b.build_bytes()).unwrap();
        let q = Syllable::parse_sequence("ㄉㄚ ㄐㄧㄚ ㄏㄠ", false).unwrap();
        let hits = dict.lookup_syllables(&q, 5);
        assert_eq!(hits[0].word, "大家好");

        let abbr = dict.lookup_abbrev(
            &[Initial::D as u8, Initial::J as u8, Initial::H as u8],
            5,
        );
        assert_eq!(abbr[0].word, "大家好");

        let eng = dict.lookup_english_prefix("lin", 5);
        assert_eq!(eng[0].word, "LINE");

        assert!(dict.lookup_bigram("大家", "好").is_some());
    }
}
