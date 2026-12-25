//! Persistent storage: LRU translation cache, history, word book (with JSON import/export),
//! and Word of the Day helper.

use crate::engines::TranslationResult;
use openidea_plugin::host::storage;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY_CACHE: &str = "cache.v1";
const KEY_HISTORY: &str = "history.v1";
const KEY_WORDBOOK: &str = "wordbook.v1";

const MAX_CACHE_ENTRIES: usize = 300;
const MAX_HISTORY_ENTRIES: usize = 150;
const MAX_WORDBOOK_ENTRIES: usize = 1000;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheEntry {
    key: String,
    result: TranslationResult,
    ts: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub original: String,
    pub translation: String,
    pub engine: String,
    pub src_lang: String,
    pub target_lang: String,
    pub ts: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WordBookEntry {
    pub id: String,
    pub original: String,
    pub translation: String,
    #[serde(default)]
    pub phonetic: Option<String>,
    #[serde(default)]
    pub src_lang: String,
    #[serde(default)]
    pub target_lang: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub ts: u64,
}

pub fn cache_key(engine: &str, src_lang: &str, target_lang: &str, query: &str) -> String {
    format!("{engine}|{src_lang}|{target_lang}|{query}")
}

pub fn get_cached(key: &str) -> Option<TranslationResult> {
    let raw = storage::get(KEY_CACHE).ok().flatten()?;
    let entries: Vec<CacheEntry> = serde_json::from_str(&raw).ok()?;
    entries.into_iter().find(|e| e.key == key).map(|e| e.result)
}

pub fn put_cached(key: String, result: TranslationResult) {
    let mut entries: Vec<CacheEntry> = storage::get(KEY_CACHE)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    entries.retain(|e| e.key != key);
    entries.insert(0, CacheEntry { key, result, ts: now_secs() });
    entries.truncate(MAX_CACHE_ENTRIES);
    if let Ok(json) = serde_json::to_string(&entries) {
        let _ = storage::set(KEY_CACHE, &json);
    }
}

pub fn clear_cache() {
    let _ = storage::delete(KEY_CACHE);
}

pub fn get_history() -> Vec<HistoryEntry> {
    storage::get(KEY_HISTORY)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn push_history(res: &TranslationResult) {
    let orig = res.original.trim();
    if orig.is_empty() || res.translation.trim().is_empty() {
        return;
    }
    let mut list = get_history();
    list.retain(|h| !(h.original == orig && h.target_lang == res.target_lang));
    list.insert(
        0,
        HistoryEntry {
            original: orig.to_owned(),
            translation: res.translation.clone(),
            engine: res.engine.clone(),
            src_lang: res.detected_lang.clone(),
            target_lang: res.target_lang.clone(),
            ts: now_secs(),
        },
    );
    list.truncate(MAX_HISTORY_ENTRIES);
    if let Ok(json) = serde_json::to_string(&list) {
        let _ = storage::set(KEY_HISTORY, &json);
    }
}

pub fn clear_history() {
    let _ = storage::delete(KEY_HISTORY);
}

pub fn get_wordbook() -> Vec<WordBookEntry> {
    storage::get(KEY_WORDBOOK)
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_wordbook(list: &[WordBookEntry]) {
    if let Ok(json) = serde_json::to_string(list) {
        let _ = storage::set(KEY_WORDBOOK, &json);
    }
}

pub fn add_wordbook_entry(res: &TranslationResult, note: Option<&str>) -> WordBookEntry {
    let orig = res.original.trim().to_owned();
    let id = format!("{}|{}", orig.to_lowercase(), res.target_lang);
    let mut list = get_wordbook();
    let existing_note = list.iter().find(|w| w.id == id).map(|w| w.note.clone()).unwrap_or_default();
    list.retain(|w| w.id != id);
    let entry = WordBookEntry {
        id,
        original: orig,
        translation: res.translation.clone(),
        phonetic: res.src_transliteration.clone().or_else(|| res.tgt_transliteration.clone()),
        src_lang: res.detected_lang.clone(),
        target_lang: res.target_lang.clone(),
        engine: res.engine.clone(),
        note: note.map(|n| n.trim().to_owned()).unwrap_or(existing_note),
        ts: now_secs(),
    };
    list.insert(0, entry.clone());
    list.truncate(MAX_WORDBOOK_ENTRIES);
    save_wordbook(&list);
    entry
}

pub fn remove_wordbook_entry(id: &str) {
    let mut list = get_wordbook();
    list.retain(|w| w.id != id);
    save_wordbook(&list);
}

pub fn update_wordbook_note(id: &str, note: &str) {
    let mut list = get_wordbook();
    if let Some(item) = list.iter_mut().find(|w| w.id == id) {
        item.note = note.trim().to_owned();
        save_wordbook(&list);
    }
}

pub fn export_wordbook_markdown() -> String {
    let list = get_wordbook();
    if list.is_empty() {
        return "# 生词本\n\n（暂无收藏）\n".to_owned();
    }
    let mut out = String::from("# 生词本\n\n| 原文 | 译文 | 音标 | 语言 | 备注 |\n| --- | --- | --- | --- | --- |\n");
    for w in list {
        let esc = |s: &str| s.replace('|', "\\|").replace('\n', " ");
        out.push_str(&format!(
            "| {} | {} | {} | {} → {} | {} |\n",
            esc(&w.original),
            esc(&w.translation),
            esc(w.phonetic.as_deref().unwrap_or("")),
            esc(&w.src_lang),
            esc(&w.target_lang),
            esc(&w.note),
        ));
    }
    out
}

pub fn export_wordbook_json() -> String {
    serde_json::to_string_pretty(&get_wordbook()).unwrap_or_else(|_| "[]".to_owned())
}

/// Imports entries from a JSON array string, merging by `id` (or `original|target_lang`).
pub fn import_wordbook_json(raw: &str) -> Result<usize, String> {
    let incoming: Vec<WordBookEntry> =
        serde_json::from_str(raw.trim()).map_err(|e| format!("JSON 格式错误：{e}"))?;
    let mut list = get_wordbook();
    let mut added = 0usize;
    for mut item in incoming {
        if item.original.trim().is_empty() || item.translation.trim().is_empty() {
            continue;
        }
        if item.target_lang.is_empty() {
            item.target_lang = "zh-CN".to_owned();
        }
        if item.id.is_empty() {
            item.id = format!("{}|{}", item.original.trim().to_lowercase(), item.target_lang);
        }
        if item.ts == 0 {
            item.ts = now_secs();
        }
        if !list.iter().any(|w| w.id == item.id) {
            list.insert(0, item);
            added += 1;
        }
    }
    list.truncate(MAX_WORDBOOK_ENTRIES);
    save_wordbook(&list);
    Ok(added)
}

const BUILTIN_DEV_WORDS: &[(&str, &str)] = &[
    ("idempotent", "幂等的（多次执行结果一致）"),
    ("immutable", "不可变的"),
    ("deterministic", "确定性的"),
    ("ephemeral", "临时的、短暂的"),
    ("heuristic", "启发式的"),
    ("orthogonal", "正交的、相互独立的"),
    ("polymorphic", "多态的"),
    ("reconciliation", "调和、状态对账"),
    ("amortized", "均摊的（复杂度）"),
    ("coalesce", "合并、聚结"),
    ("debounce", "防抖"),
    ("throttle", "节流"),
    ("preempt", "抢占"),
    ("reentrant", "可重入的"),
    ("speculative", "推测性的（执行）"),
    ("transitive", "传递的（依赖）"),
    ("canonical", "规范的、标准的"),
    ("contiguous", "连续的（内存）"),
    ("provenance", "来源、溯源"),
    ("degenerate", "退化的"),
    ("arbitrary", "任意的"),
    ("verbosity", "冗长程度、日志详略"),
    ("obsolete", "过时的、废弃的"),
    ("deprecated", "已弃用的"),
    ("monomorphic", "单态的"),
    ("sentinel", "哨兵值"),
    ("boilerplate", "样板代码"),
    ("throughput", "吞吐量"),
    ("latency", "延迟"),
    ("resilient", "有弹性的、容错的"),
];

pub fn pick_word_of_day(seed_offset: u64) -> (String, String, bool) {
    let list = get_wordbook();
    let idx = (now_secs() / 60).wrapping_add(seed_offset) as usize;
    if !list.is_empty() {
        let w = &list[idx % list.len()];
        (w.original.clone(), w.translation.clone(), true)
    } else {
        let (en, zh) = BUILTIN_DEV_WORDS[idx % BUILTIN_DEV_WORDS.len()];
        (en.to_owned(), zh.to_owned(), false)
    }
}
