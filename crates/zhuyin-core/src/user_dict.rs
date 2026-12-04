use crate::bopomofo::Syllable;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserWordEntry {
    pub word: String,
    pub syllables: Vec<u16>,
    pub count: f32,
    pub last_used_secs: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedUserDict {
    words: HashMap<String, UserWordEntry>,
    bigrams: HashMap<String, f32>,
}

/// Dynamic user-learning dictionary tracking:
/// - Frequently selected words with gentle recency boost (time decay)
/// - Newly composed multi-character phrases (自造詞)
/// - User-specific word bigrams
#[derive(Debug, Clone, Default)]
pub struct UserDict {
    data: PersistedUserDict,
    path: Option<PathBuf>,
    dirty: bool,
}

impl UserDict {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn load_or_create<P: AsRef<Path>>(path: P) -> Self {
        let p = path.as_ref().to_path_buf();
        let data = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedUserDict>(&s).ok())
            .unwrap_or_default();
        Self {
            data,
            path: Some(p),
            dirty: false,
        }
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let payload = serde_json::to_string_pretty(&self.data).unwrap_or_else(|_| "{}".into());
        std::fs::write(&tmp, payload)?;
        std::fs::rename(&tmp, path)?;
        self.dirty = false;
        Ok(())
    }

    /// Record a committed or selected word/phrase along with its syllable reading.
    pub fn record_word(&mut self, word: &str, syllables: &[Syllable]) {
        if word.is_empty() {
            return;
        }
        let now = now_epoch_secs();
        let key = word_key(word, syllables);
        let raw_syls: Vec<u16> = syllables.iter().map(|s| s.raw()).collect();

        match self.data.words.get_mut(&key) {
            Some(entry) => {
                entry.count = (entry.count + 1.0).min(10_000.0);
                entry.last_used_secs = now;
            }
            None => {
                self.data.words.insert(
                    key,
                    UserWordEntry {
                        word: word.to_string(),
                        syllables: raw_syls,
                        count: 1.0,
                        last_used_secs: now,
                    },
                );
            }
        }
        self.dirty = true;
    }

    /// Record a transition from `prev_word` -> `cur_word`.
    pub fn record_bigram(&mut self, prev_word: &str, cur_word: &str) {
        if prev_word.is_empty() || cur_word.is_empty() {
            return;
        }
        let key = format!("{prev_word}\t{cur_word}");
        let c = self.data.bigrams.entry(key).or_insert(0.0);
        *c = (*c + 1.0).min(5_000.0);
        self.dirty = true;
    }

    /// Look up user-learned words matching `query_syllables` (exact or toneless).
    pub fn lookup_syllables(&self, query_syllables: &[Syllable]) -> Vec<(String, Vec<Syllable>, f32)> {
        if query_syllables.is_empty() || self.data.words.is_empty() {
            return Vec::new();
        }
        let now = now_epoch_secs();
        let mut out = Vec::new();
        for entry in self.data.words.values() {
            if entry.syllables.len() != query_syllables.len() {
                continue;
            }
            let entry_syls: Vec<Syllable> = entry
                .syllables
                .iter()
                .map(|&r| Syllable::from_raw(r))
                .collect();
            if entry_syls
                .iter()
                .zip(query_syllables.iter())
                .all(|(ds, qs)| ds.matches_query(*qs))
            {
                let boost = compute_word_boost(entry.count, entry.last_used_secs, now);
                out.push((entry.word.clone(), entry_syls, boost));
            }
        }
        out.sort_by(|a, b| b.2.total_cmp(&a.2));
        out
    }

    /// Look up user-learned phrases by abbreviated first symbols (簡拼).
    pub fn lookup_abbrev(&self, first_symbols: &[u8]) -> Vec<(String, Vec<Syllable>, f32)> {
        if first_symbols.is_empty() || self.data.words.is_empty() {
            return Vec::new();
        }
        let now = now_epoch_secs();
        let mut out = Vec::new();
        for entry in self.data.words.values() {
            if entry.syllables.len() != first_symbols.len() {
                continue;
            }
            let entry_syls: Vec<Syllable> = entry
                .syllables
                .iter()
                .map(|&r| Syllable::from_raw(r))
                .collect();
            if entry_syls
                .iter()
                .zip(first_symbols.iter())
                .all(|(s, &id)| s.first_symbol_id() == id)
            {
                let boost = compute_word_boost(entry.count, entry.last_used_secs, now);
                out.push((entry.word.clone(), entry_syls, boost));
            }
        }
        out.sort_by(|a, b| b.2.total_cmp(&a.2));
        out
    }

    /// Additive log-score boost for a word already found in the system dictionary.
    pub fn word_boost(&self, word: &str, syllables: &[Syllable]) -> f32 {
        let key = word_key(word, syllables);
        if let Some(entry) = self.data.words.get(&key) {
            return compute_word_boost(entry.count, entry.last_used_secs, now_epoch_secs());
        }
        0.0
    }

    pub fn bigram_boost(&self, prev_word: &str, cur_word: &str) -> f32 {
        let key = format!("{prev_word}\t{cur_word}");
        if let Some(&count) = self.data.bigrams.get(&key) {
            return (1.0 + count).ln() * 1.4;
        }
        0.0
    }

    pub fn word_count(&self) -> usize {
        self.data.words.len()
    }

    /// Clear all learned dynamic frequencies and bigrams, and immediately persist if backed by a file.
    pub fn clear(&mut self) -> std::io::Result<()> {
        self.data.words.clear();
        self.data.bigrams.clear();
        self.dirty = true;
        self.save()
    }
}

fn word_key(word: &str, syllables: &[Syllable]) -> String {
    let mut s = String::with_capacity(word.len() + syllables.len() * 5 + 1);
    s.push_str(word);
    s.push('|');
    for (idx, syl) in syllables.iter().enumerate() {
        if idx > 0 {
            s.push(' ');
        }
        s.push_str(&syl.to_zhuyin_string());
    }
    s
}

fn compute_word_boost(count: f32, last_used_secs: u64, now_secs: u64) -> f32 {
    let age_days = now_secs.saturating_sub(last_used_secs) as f32 / 86_400.0;
    // Gentle half-life (~30 days) for recency bonus, permanent log(count) floor.
    // Bounded to +3.5 so habit memory reorders same-reading homophones smoothly without
    // overriding exact syllable segmentation or exact full-span matches.
    let recency = 0.9 * (-age_days / 30.0).exp();
    let freq_term = (1.0 + count).ln() * 0.95;
    (freq_term + recency).min(3.5)
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
