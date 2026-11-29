use crate::binary_dict::BinaryDict;
use crate::bopomofo::{BopomofoToken, Final, Initial, Medial, Syllable, Tone};
use crate::fuzzy::FuzzyConfig;
use crate::keymap::daqian_keys_to_preview;
use crate::splitter::{SyllableMatchKind, build_syllable_lattice};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Minimum (highest) custom word priority.
pub const MIN_CUSTOM_PRIORITY: u8 = 1;
/// Maximum (lowest) custom word priority.
pub const MAX_CUSTOM_PRIORITY: u8 = 9;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomWordEntry {
    pub word: String,
    pub syllables: Vec<u16>,
    /// Priority 1..=9 where 1 = highest priority (第一優先), 9 = lowest priority (第九優先).
    pub priority: u8,
}

impl CustomWordEntry {
    pub fn syllable_objs(&self) -> Vec<Syllable> {
        self.syllables
            .iter()
            .map(|&raw| Syllable::from_raw(raw))
            .collect()
    }

    pub fn zhuyin_display(&self) -> String {
        self.syllables
            .iter()
            .map(|&raw| Syllable::from_raw(raw).to_zhuyin_string())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedCustomDict {
    #[serde(default)]
    entries: Vec<CustomWordEntry>,
}

/// User-configured priority words (`priority` 1..=9, smaller number = higher priority).
/// Entries always sort ahead of normal system dictionary and learned words for matching readings,
/// and also receive strong positive Viterbi boosts for continuous sentence decoding.
#[derive(Debug, Clone, Default)]
pub struct CustomDict {
    entries: Vec<CustomWordEntry>,
    path: Option<PathBuf>,
    dirty: bool,
}

impl CustomDict {
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn load_or_create<P: AsRef<Path>>(path: P) -> Self {
        let p = path.as_ref().to_path_buf();
        let mut entries = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<PersistedCustomDict>(&s).ok())
            .map(|d| d.entries)
            .unwrap_or_default();
        for e in &mut entries {
            e.priority = e.priority.clamp(MIN_CUSTOM_PRIORITY, MAX_CUSTOM_PRIORITY);
        }
        sort_entries(&mut entries);
        Self {
            entries,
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
        let persisted = PersistedCustomDict {
            entries: self.entries.clone(),
        };
        let tmp = path.with_extension("json.tmp");
        let payload = serde_json::to_string_pretty(&persisted).unwrap_or_else(|_| "{}".into());
        std::fs::write(&tmp, payload)?;
        std::fs::rename(&tmp, path)?;
        self.dirty = false;
        Ok(())
    }

    pub fn entries(&self) -> &[CustomWordEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Insert a new custom priority word or update priority if an identical `(word, syllables)` exists.
    /// Returns the index of the inserted/updated entry after sorting.
    pub fn upsert(&mut self, word: impl Into<String>, syllables: &[Syllable], priority: u8) -> Option<usize> {
        let word = word.into().trim().to_string();
        if word.is_empty() || syllables.is_empty() {
            return None;
        }
        let priority = priority.clamp(MIN_CUSTOM_PRIORITY, MAX_CUSTOM_PRIORITY);
        let raw: Vec<u16> = syllables.iter().map(|s| s.raw()).collect();

        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.word == word && e.syllables == raw)
        {
            existing.priority = priority;
        } else {
            self.entries.push(CustomWordEntry {
                word: word.clone(),
                syllables: raw.clone(),
                priority,
            });
        }
        sort_entries(&mut self.entries);
        self.dirty = true;
        self.entries
            .iter()
            .position(|e| e.word == word && e.syllables == raw)
    }

    /// Update an entry at `index` with new word, syllables, and priority.
    pub fn update_at(
        &mut self,
        index: usize,
        word: impl Into<String>,
        syllables: &[Syllable],
        priority: u8,
    ) -> bool {
        let word = word.into().trim().to_string();
        if index >= self.entries.len() || word.is_empty() || syllables.is_empty() {
            return false;
        }
        let priority = priority.clamp(MIN_CUSTOM_PRIORITY, MAX_CUSTOM_PRIORITY);
        let raw: Vec<u16> = syllables.iter().map(|s| s.raw()).collect();

        // Remove the old entry first so duplicates merge cleanly
        self.entries.remove(index);
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.word == word && e.syllables == raw)
        {
            existing.priority = priority;
        } else {
            self.entries.push(CustomWordEntry {
                word,
                syllables: raw,
                priority,
            });
        }
        sort_entries(&mut self.entries);
        self.dirty = true;
        true
    }

    pub fn set_priority(&mut self, index: usize, priority: u8) -> bool {
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        let p = priority.clamp(MIN_CUSTOM_PRIORITY, MAX_CUSTOM_PRIORITY);
        if entry.priority == p {
            return false;
        }
        entry.priority = p;
        sort_entries(&mut self.entries);
        self.dirty = true;
        true
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.entries.len() {
            return false;
        }
        self.entries.remove(index);
        self.dirty = true;
        true
    }

    /// Look up custom words matching `query_syllables` (exact or toneless).
    /// Returns `(word, syllables, priority)` ordered by `priority ASC` (1 before 9).
    pub fn lookup_syllables(&self, query_syllables: &[Syllable]) -> Vec<(String, Vec<Syllable>, u8)> {
        if query_syllables.is_empty() || self.entries.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in &self.entries {
            if entry.syllables.len() != query_syllables.len() {
                continue;
            }
            let entry_syls = entry.syllable_objs();
            if entry_syls
                .iter()
                .zip(query_syllables.iter())
                .all(|(ds, qs)| ds.matches_query(*qs))
            {
                out.push((entry.word.clone(), entry_syls, entry.priority));
            }
        }
        out.sort_by_key(|(_, _, p)| *p);
        out
    }

    /// Look up custom words by abbreviated first symbols (簡拼).
    /// Returns `(word, syllables, priority)` ordered by `priority ASC`.
    pub fn lookup_abbrev(&self, first_symbols: &[u8]) -> Vec<(String, Vec<Syllable>, u8)> {
        if first_symbols.is_empty() || self.entries.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for entry in &self.entries {
            if entry.syllables.len() != first_symbols.len() {
                continue;
            }
            let entry_syls = entry.syllable_objs();
            if entry_syls
                .iter()
                .zip(first_symbols.iter())
                .all(|(s, &id)| s.first_symbol_id() == id)
            {
                out.push((entry.word.clone(), entry_syls, entry.priority));
            }
        }
        out.sort_by_key(|(_, _, p)| *p);
        out
    }

    /// Find the highest (numerically lowest) custom priority matching `(word, syllables)`.
    pub fn priority_for(&self, word: &str, syllables: &[Syllable]) -> Option<u8> {
        let mut best: Option<u8> = None;
        for entry in &self.entries {
            if entry.word != word || entry.syllables.len() != syllables.len() {
                continue;
            }
            let matches = entry
                .syllables
                .iter()
                .zip(syllables.iter())
                .all(|(&raw, &s)| Syllable::from_raw(raw).matches_query(s));
            if matches {
                best = Some(match best {
                    Some(cur) => cur.min(entry.priority),
                    None => entry.priority,
                });
            }
        }
        best
    }

    pub fn export_json(&self) -> Result<String, serde_json::Error> {
        let persisted = PersistedCustomDict {
            entries: self.entries.clone(),
        };
        serde_json::to_string_pretty(&persisted)
    }

    pub fn export_tsv(&self) -> String {
        let mut out = String::from("# word\tzhuyin\tpriority(1-9)\n");
        for entry in &self.entries {
            out.push_str(&format!(
                "{}\t{}\t{}\n",
                entry.word,
                entry.zhuyin_display(),
                entry.priority
            ));
        }
        out
    }

    pub fn import_json(&mut self, json: &str) -> Result<usize, String> {
        let imported: Vec<CustomWordEntry> =
            if let Ok(wrapped) = serde_json::from_str::<PersistedCustomDict>(json) {
                wrapped.entries
            } else if let Ok(list) = serde_json::from_str::<Vec<CustomWordEntry>>(json) {
                list
            } else {
                return Err("無法解析 JSON 檔案格式".into());
            };

        let mut count = 0usize;
        for e in imported {
            let syls = e.syllable_objs();
            if self.upsert(e.word, &syls, e.priority).is_some() {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn import_tsv(&mut self, tsv: &str, dict: &BinaryDict) -> Result<usize, String> {
        let mut count = 0usize;
        for line in tsv.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = trimmed.split('\t').map(|s| s.trim()).collect();
            let word = cols[0];
            if word.is_empty() {
                continue;
            }

            let (syls_opt, prio) = match cols.len() {
                1 => (dict.lookup_word_reading(word), 1u8),
                2 => {
                    if let Ok(p) = cols[1].parse::<u8>() {
                        (dict.lookup_word_reading(word), p)
                    } else {
                        (parse_reading_input(cols[1]), 1u8)
                    }
                }
                _ => {
                    let syls = if cols[1].is_empty() {
                        dict.lookup_word_reading(word)
                    } else {
                        parse_reading_input(cols[1])
                    };
                    let prio = cols[2].parse::<u8>().unwrap_or(1);
                    (syls, prio)
                }
            };

            if let Some(syls) = syls_opt
                && self.upsert(word, &syls, prio).is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn export_file(&self, path: &Path) -> Result<(), String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let content = if ext == "json" {
            self.export_json().map_err(|e| format!("JSON 序列化失敗: {e}"))?
        } else {
            self.export_tsv()
        };
        std::fs::write(path, content).map_err(|e| format!("寫入檔案失敗: {e}"))
    }

    pub fn import_file(&mut self, path: &Path, dict: &BinaryDict) -> Result<usize, String> {
        let content = std::fs::read_to_string(path).map_err(|e| format!("讀取檔案失敗: {e}"))?;
        let trimmed = content.trim_start_matches('\u{feff}').trim();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "json" || trimmed.starts_with('{') || trimmed.starts_with('[') {
            self.import_json(trimmed)
        } else {
            self.import_tsv(trimmed, dict)
        }
    }
}

fn sort_entries(entries: &mut [CustomWordEntry]) {
    entries.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.word.cmp(&b.word))
            .then_with(|| a.syllables.cmp(&b.syllables))
    });
}

/// Convert priority `1..=9` (1 = highest) into a strong monotonic Viterbi score boost.
pub fn custom_priority_boost(priority: u8) -> f32 {
    let p = priority.clamp(MIN_CUSTOM_PRIORITY, MAX_CUSTOM_PRIORITY);
    // Priority 1 -> +34.0, Priority 2 -> +31.0, ..., Priority 9 -> +10.0.
    // Normal dictionary + learned words top out around +5.5, so every custom priority level
    // decisively wins over non-custom words while strictly preserving 1 > 2 > ... > 9 ordering.
    10.0 + (MAX_CUSTOM_PRIORITY - p) as f32 * 3.0
}

/// Parse user-entered Zhuyin reading string into syllables.
/// Supports:
/// 1. Space-separated Bopomofo (`"ㄉㄚˋ ㄐㄧㄚ"`, `"ㄋㄧˇ ㄏㄠˇ"`)
/// 2. Continuous Bopomofo without spaces (`"ㄉㄚˋㄐㄧㄚ"`, `"ㄋㄧˇㄏㄠˇ"`)
/// 3. Daqian QWERTY keycodes (`"su3 cl3"`, `"su3cl3"`, `"284ru8"`)
pub fn parse_reading_input(input: &str) -> Option<Vec<Syllable>> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Standard space-separated Bopomofo
    if let Some(seq) = Syllable::parse_sequence(trimmed, true) {
        return Some(seq);
    }

    // 2. Continuous Bopomofo without spaces (or mixed with spaces)
    if let Some(seq) = parse_continuous_bopomofo(trimmed) {
        return Some(seq);
    }

    // 3. Daqian QWERTY keycodes (with or without spaces)
    if trimmed.is_ascii() {
        // First try splitting by spaces (each token as a single syllable or preview)
        let mut by_parts = Vec::new();
        let mut all_ok = true;
        for part in trimmed.split_whitespace() {
            let preview = daqian_keys_to_preview(part);
            if let Some(s) = Syllable::parse(&preview, true) {
                by_parts.push(s);
            } else if let Some(mut sub) = parse_daqian_continuous(part) {
                by_parts.append(&mut sub);
            } else {
                all_ok = false;
                break;
            }
        }
        if all_ok && !by_parts.is_empty() {
            return Some(by_parts);
        }
        return parse_daqian_continuous(trimmed);
    }

    None
}

fn parse_continuous_bopomofo(s: &str) -> Option<Vec<Syllable>> {
    let mut out = Vec::new();
    let mut initial = Initial::None;
    let mut medial = Medial::None;
    let mut final_ = Final::None;
    let mut tone = Tone::Unspecified;
    let mut pending_neutral = false;
    let mut has_body = false;

    let flush = |out: &mut Vec<Syllable>,
                 initial: &mut Initial,
                 medial: &mut Medial,
                 final_: &mut Final,
                 tone: &mut Tone,
                 pending_neutral: &mut bool,
                 has_body: &mut bool|
     -> bool {
        if !*has_body {
            return true;
        }
        let resolved_tone = if *tone == Tone::Unspecified {
            if *pending_neutral {
                Tone::Neutral
            } else {
                Tone::First
            }
        } else {
            *tone
        };
        let syl = Syllable::new(*initial, *medial, *final_, resolved_tone);
        if !syl.is_plausible_mandarin() {
            return false;
        }
        out.push(syl);
        *initial = Initial::None;
        *medial = Medial::None;
        *final_ = Final::None;
        *tone = Tone::Unspecified;
        *pending_neutral = false;
        *has_body = false;
        true
    };

    for ch in s.chars() {
        if ch.is_whitespace() || ch == 'ˉ' || ch == '1' {
            if has_body {
                tone = Tone::First;
                if !flush(
                    &mut out,
                    &mut initial,
                    &mut medial,
                    &mut final_,
                    &mut tone,
                    &mut pending_neutral,
                    &mut has_body,
                ) {
                    return None;
                }
            }
            continue;
        }
        let tok = BopomofoToken::from_char(ch)?;
        match tok {
            BopomofoToken::Initial(i) => {
                if has_body {
                    if !flush(
                        &mut out,
                        &mut initial,
                        &mut medial,
                        &mut final_,
                        &mut tone,
                        &mut pending_neutral,
                        &mut has_body,
                    ) {
                        return None;
                    }
                }
                initial = i;
                has_body = true;
            }
            BopomofoToken::Medial(m) => {
                if medial != Medial::None || final_ != Final::None {
                    if !flush(
                        &mut out,
                        &mut initial,
                        &mut medial,
                        &mut final_,
                        &mut tone,
                        &mut pending_neutral,
                        &mut has_body,
                    ) {
                        return None;
                    }
                }
                medial = m;
                has_body = true;
            }
            BopomofoToken::Final(f) => {
                if final_ != Final::None {
                    if !flush(
                        &mut out,
                        &mut initial,
                        &mut medial,
                        &mut final_,
                        &mut tone,
                        &mut pending_neutral,
                        &mut has_body,
                    ) {
                        return None;
                    }
                }
                final_ = f;
                has_body = true;
            }
            BopomofoToken::Tone(t) => {
                if !has_body && t == Tone::Neutral {
                    pending_neutral = true;
                } else if has_body {
                    tone = t;
                    if !flush(
                        &mut out,
                        &mut initial,
                        &mut medial,
                        &mut final_,
                        &mut tone,
                        &mut pending_neutral,
                        &mut has_body,
                    ) {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        }
    }

    if !flush(
        &mut out,
        &mut initial,
        &mut medial,
        &mut final_,
        &mut tone,
        &mut pending_neutral,
        &mut has_body,
    ) {
        return None;
    }

    if out.is_empty() { None } else { Some(out) }
}

fn parse_daqian_continuous(raw_keys: &str) -> Option<Vec<Syllable>> {
    let strict_fuzzy = FuzzyConfig {
        an_ang: false,
        en_eng: false,
        zh_z: false,
        ch_c: false,
        sh_s: false,
        n_l: false,
        f_h: false,
        r_l: false,
        adjacent_key_typo: false,
    };
    let lower = raw_keys.to_ascii_lowercase();
    let key_len = lower.chars().count();
    let lattice = build_syllable_lattice(&lower, &strict_fuzzy);

    // Simple DP to find exact (non-abbrev, non-typo) syllable sequence covering 0..key_len
    let mut best: Vec<Option<(f32, Vec<Syllable>)>> = vec![None; key_len + 1];
    best[0] = Some((0.0, Vec::new()));

    for pos in 0..key_len {
        let Some((cur_score, cur_syls)) = best[pos].clone() else {
            continue;
        };
        for edge in &lattice[pos] {
            if edge.kind != SyllableMatchKind::Exact {
                continue;
            }
            let Some(mut syl) = edge.syllable else {
                continue;
            };
            if syl.tone() == Tone::Unspecified {
                syl = Syllable::new(syl.initial(), syl.medial(), syl.final_(), Tone::First);
            }
            let next_score = cur_score + edge.penalty - 0.1;
            let replace = match &best[edge.end] {
                Some((s, _)) => next_score > *s,
                None => true,
            };
            if replace {
                let mut next = cur_syls.clone();
                next.push(syl);
                best[edge.end] = Some((next_score, next));
            }
        }
    }

    best[key_len].as_ref().map(|(_, syls)| syls.clone()).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binary_dict::DictBuilder;

    #[test]
    fn parses_various_reading_formats() {
        let s1 = parse_reading_input("ㄋㄧˇ ㄏㄠˇ").unwrap();
        let s2 = parse_reading_input("ㄋㄧˇㄏㄠˇ").unwrap();
        let s3 = parse_reading_input("su3 cl3").unwrap();
        let s4 = parse_reading_input("su3cl3").unwrap();
        assert_eq!(s1.len(), 2);
        assert_eq!(s1, s2);
        assert_eq!(s1, s3);
        assert_eq!(s1, s4);
    }

    #[test]
    fn orders_by_priority_and_roundtrips_json_tsv() {
        let mut b = DictBuilder::new();
        b.add_word("妳", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 5000.0);
        b.add_word("擬", Syllable::parse_sequence("ㄋㄧˇ", true).unwrap(), 4000.0);
        let dict = BinaryDict::from_bytes(b.build_bytes()).unwrap();

        let mut cd = CustomDict::in_memory();
        let ni3 = Syllable::parse_sequence("ㄋㄧˇ", true).unwrap();
        cd.upsert("擬", &ni3, 5);
        cd.upsert("妳", &ni3, 1);

        let hits = cd.lookup_syllables(&ni3);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, "妳");
        assert_eq!(hits[0].2, 1);
        assert_eq!(hits[1].0, "擬");
        assert_eq!(hits[1].2, 5);

        let json = cd.export_json().unwrap();
        let mut cd2 = CustomDict::in_memory();
        assert_eq!(cd2.import_json(&json).unwrap(), 2);
        assert_eq!(cd2.entries(), cd.entries());

        let tsv = cd.export_tsv();
        let mut cd3 = CustomDict::in_memory();
        assert_eq!(cd3.import_tsv(&tsv, &dict).unwrap(), 2);
        assert_eq!(cd3.entries(), cd.entries());
    }
}
