//! Text helpers: camelCase/snake_case splitting, UTF-16 word picking, auto language flip,
//! naming-style conversions for Replace with Translation, and URL encoding.

use openidea_plugin::{Position, Range};

/// Splits camelCase, PascalCase, snake_case, kebab-case, and acronyms like `HTTPResponseCode`.
pub fn split_camel_case(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if chars.iter().all(|c| c.is_lowercase() && c.is_alphabetic()) {
        return vec![text.to_owned()];
    }

    let mut result = Vec::new();
    let mut word_start: Option<usize> = None;
    let mut prev_kind = CharKind::Other;

    for (idx, &ch) in chars.iter().enumerate() {
        let cur_kind = char_kind(ch);
        if cur_kind.is_letter() {
            if !prev_kind.is_letter() {
                if let Some(start) = word_start.take() {
                    result.push(chars[start..idx].iter().collect());
                }
            }

            if word_start.is_none() {
                word_start = Some(idx);
            } else if cur_kind == CharKind::Upper && prev_kind == CharKind::Lower {
                let start = word_start.unwrap();
                result.push(chars[start..idx].iter().collect());
                word_start = Some(idx);
            } else if let Some(start) = word_start {
                if idx - start > 1 && cur_kind == CharKind::Lower && prev_kind == CharKind::Upper {
                    result.push(chars[start..idx - 1].iter().collect());
                    word_start = Some(idx - 1);
                }
            }
        } else if word_start.is_none() || (!prev_kind.is_letter() && prev_kind == cur_kind) {
            if word_start.is_none() {
                word_start = Some(idx);
            }
        } else {
            let start = word_start.unwrap();
            result.push(chars[start..idx].iter().collect());
            word_start = Some(idx);
        }
        prev_kind = cur_kind;
    }

    if let Some(start) = word_start {
        result.push(chars[start..].iter().collect());
    }

    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharKind {
    Upper,
    Lower,
    LetterOther,
    Digit,
    Whitespace,
    Other,
}

impl CharKind {
    fn is_letter(self) -> bool {
        matches!(self, CharKind::Upper | CharKind::Lower | CharKind::LetterOther)
    }
}

fn char_kind(c: char) -> CharKind {
    if c.is_uppercase() {
        CharKind::Upper
    } else if c.is_lowercase() {
        CharKind::Lower
    } else if c.is_alphabetic() {
        CharKind::LetterOther
    } else if c.is_ascii_digit() {
        CharKind::Digit
    } else if c.is_whitespace() {
        CharKind::Whitespace
    } else {
        CharKind::Other
    }
}

/// Converts a code identifier (e.g. `getUserNameById`, `user_id`, `max-retry-count`)
/// into space-separated words suitable for translation. Leaves normal sentences untouched.
pub fn normalize_for_translation(raw: &str, split_camel: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !split_camel {
        return trimmed.to_owned();
    }
    // Keep multi-line or prose with spaces mostly intact unless it looks like a single token.
    let has_whitespace = trimmed.chars().any(char::is_whitespace);
    if has_whitespace {
        return trimmed.to_owned();
    }
    if contains_cjk(trimmed) {
        return trimmed.to_owned();
    }
    let has_separator = trimmed.contains(['_', '-', '.', '/']);
    let has_upper_after_lower = trimmed
        .chars()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|w| w[0].is_lowercase() && w[1].is_uppercase());
    let has_acronym_split = trimmed
        .chars()
        .collect::<Vec<_>>()
        .windows(3)
        .any(|w| w[0].is_uppercase() && w[1].is_uppercase() && w[2].is_lowercase());
    if !has_separator && !has_upper_after_lower && !has_acronym_split {
        return trimmed.to_owned();
    }

    let parts = split_camel_case(trimmed);
    let words: Vec<String> = parts
        .into_iter()
        .filter(|p| p.chars().any(|c| c.is_alphanumeric()))
        .map(|p| {
            // Preserve pure acronyms like HTTP / ID while lowering ordinary capitalized words.
            if p.len() > 1 && p.chars().all(|c| c.is_ascii_uppercase()) {
                p
            } else {
                p.to_lowercase()
            }
        })
        .collect();
    if words.is_empty() {
        trimmed.to_owned()
    } else {
        words.join(" ")
    }
}

pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF
        | 0x3400..=0x4DBF
        | 0x3040..=0x30FF
        | 0xAC00..=0xD7AF
    )
}

pub fn contains_cjk(s: &str) -> bool {
    s.chars().any(is_cjk)
}

/// Counts CJK vs Latin letters to decide if auto-flip zh <-> en should trigger.
pub fn resolve_target_lang(text: &str, configured_target: &str, auto_flip: bool) -> String {
    if configured_target == "auto" {
        return detect_zh_en_target(text).to_owned();
    }
    if !auto_flip {
        return configured_target.to_owned();
    }
    let mut cjk = 0usize;
    let mut latin = 0usize;
    for c in text.chars() {
        if is_cjk(c) {
            cjk += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    let is_target_zh = configured_target.starts_with("zh");
    let is_target_en = configured_target == "en";

    if is_target_zh && cjk > 0 && cjk >= latin {
        "en".to_owned()
    } else if is_target_en && latin > 0 && latin > cjk * 2 {
        "zh-CN".to_owned()
    } else {
        configured_target.to_owned()
    }
}

/// Detects target language for automatic zh <-> en mode on a single text chunk.
pub fn detect_zh_en_target(text: &str) -> &'static str {
    let mut cjk = 0usize;
    let mut latin = 0usize;
    for c in text.chars() {
        if is_cjk(c) {
            cjk += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if cjk > 0 && cjk >= latin {
        "en"
    } else {
        "zh-CN"
    }
}

/// Checks whether a multi-line text contains lines targeting different languages (zh-CN vs en).
pub fn has_mixed_zh_en_lines(text: &str) -> bool {
    let mut saw_en_target = false;
    let mut saw_zh_target = false;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.chars().any(char::is_alphabetic) {
            continue;
        }
        if detect_zh_en_target(trimmed) == "en" {
            saw_en_target = true;
        } else {
            saw_zh_target = true;
        }
        if saw_en_target && saw_zh_target {
            return true;
        }
    }
    false
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_word_sub_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Picks the identifier or sub-word around `caret` from `doc_text`, returning `(range, text)`.
/// All column positions are UTF-16 code units, matching OpenIDEA's `Position`.
pub fn pick_word_at_caret(doc_text: &str, caret: Position, exclusive: bool) -> Option<(Range, String)> {
    let line_str = doc_text.split('\n').nth(caret.line as usize)?;
    let line_str = line_str.strip_suffix('\r').unwrap_or(line_str);
    let chars: Vec<(usize, u32, char)> = {
        let mut out = Vec::new();
        let mut u16_col = 0u32;
        for (byte_idx, c) in line_str.char_indices() {
            out.push((byte_idx, u16_col, c));
            u16_col += c.len_utf16() as u32;
        }
        out
    };
    if chars.is_empty() {
        return None;
    }

    // Find char index at or just before caret.character.
    let caret_idx = chars
        .iter()
        .position(|&(_, col, _)| col >= caret.character)
        .unwrap_or(chars.len());

    let pred = if exclusive { is_word_sub_char } else { is_ident_char };

    let mut anchor = None;
    if caret_idx < chars.len() && pred(chars[caret_idx].2) {
        anchor = Some(caret_idx);
    } else if caret_idx > 0 && pred(chars[caret_idx - 1].2) {
        anchor = Some(caret_idx - 1);
    }
    let anchor = anchor?;

    let mut start = anchor;
    while start > 0 && pred(chars[start - 1].2) {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && pred(chars[end].2) {
        end += 1;
    }

    // For exclusive mode, further narrow to the camelCase segment containing anchor.
    if exclusive {
        let sub_slice: String = chars[start..end].iter().map(|c| c.2).collect();
        let parts = split_camel_case(&sub_slice);
        let rel = anchor - start;
        let mut offset = 0usize;
        for part in parts {
            let len = part.chars().count();
            if rel < offset + len {
                start += offset;
                end = start + len;
                break;
            }
            offset += len;
        }
    }

    let start_col = chars[start].1;
    let end_col = if end < chars.len() {
        chars[end].1
    } else {
        chars.last().map(|&(_, col, ch)| col + ch.len_utf16() as u32).unwrap_or(start_col)
    };
    let text: String = chars[start..end].iter().map(|c| c.2).collect();
    if text.trim().is_empty() {
        return None;
    }
    Some((
        Range::new(Position::new(caret.line, start_col), Position::new(caret.line, end_col)),
        text,
    ))
}

/// Naming format candidates for "Replace with Translation".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseVariant {
    pub key: &'static str,
    pub label: &'static str,
    pub text: String,
}

fn words_from_translation(s: &str) -> Vec<String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut words = Vec::new();
    let mut buf = String::new();
    for c in trimmed.chars() {
        if c.is_alphanumeric() {
            buf.push(c);
        } else if !buf.is_empty() {
            words.push(std::mem::take(&mut buf));
        }
    }
    if !buf.is_empty() {
        words.push(buf);
    }
    // Further split any camelCase chunks.
    let mut final_words = Vec::new();
    for w in words {
        for part in split_camel_case(&w) {
            let p = part.trim();
            if !p.is_empty() && p.chars().any(|c| c.is_alphanumeric()) {
                final_words.push(p.to_lowercase());
            }
        }
    }
    final_words
}

fn capitalize(w: &str) -> String {
    let mut chars = w.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn build_replace_variants(translated: &str) -> Vec<CaseVariant> {
    let raw = translated.trim().to_owned();
    let mut variants = vec![CaseVariant {
        key: "raw",
        label: "原样文本",
        text: raw.clone(),
    }];

    // Only offer identifier casing transforms for ASCII-friendly multi-word or single-word outputs.
    let has_cjk = contains_cjk(&raw);
    if has_cjk {
        return variants;
    }

    let words = words_from_translation(&raw);
    if words.is_empty() {
        return variants;
    }

    let camel = {
        let mut s = String::new();
        for (i, w) in words.iter().enumerate() {
            if i == 0 {
                s.push_str(w);
            } else {
                s.push_str(&capitalize(w));
            }
        }
        s
    };
    let pascal = words.iter().map(|w| capitalize(w)).collect::<String>();
    let snake = words.join("_");
    let screaming = words.iter().map(|w| w.to_ascii_uppercase()).collect::<Vec<_>>().join("_");
    let kebab = words.join("-");

    let push_unique = |list: &mut Vec<CaseVariant>, key: &'static str, label: &'static str, text: String| {
        if !text.is_empty() && !list.iter().any(|v| v.text == text) {
            list.push(CaseVariant { key, label, text });
        }
    };

    push_unique(&mut variants, "camel", "camelCase", camel);
    push_unique(&mut variants, "pascal", "PascalCase", pascal);
    push_unique(&mut variants, "snake", "snake_case", snake);
    push_unique(&mut variants, "screaming", "SCREAMING_SNAKE_CASE", screaming);
    push_unique(&mut variants, "kebab", "kebab-case", kebab);

    variants
}

/// Percent-encodes a string per RFC 3986 (application/x-www-form-urlencoded safe).
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(hex_upper(b >> 4));
            out.push(hex_upper(b & 0x0F));
        }
    }
    out
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        _ => (b'A' + (n - 10)) as char,
    }
}

/// Splits long text into chunks under `max_chars`, breaking on sentence punctuation or whitespace.
pub fn split_sentences(text: &str, max_chars: usize) -> Vec<String> {
    if text.chars().count() <= max_chars {
        return vec![text.to_owned()];
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut cur_len = 0usize;
    let breaks = ['\n', '。', '！', '？', '.', '!', '?', ';', '；', ' '];

    let mut remaining = text;
    while !remaining.is_empty() {
        let mut next_break = remaining.len();
        for (i, c) in remaining.char_indices() {
            if breaks.contains(&c) {
                next_break = i + c.len_utf8();
                break;
            }
        }
        let seg = &remaining[..next_break];
        let seg_len = seg.chars().count();
        if cur_len + seg_len <= max_chars {
            current.push_str(seg);
            cur_len += seg_len;
        } else {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                cur_len = 0;
            }
            if seg_len <= max_chars {
                current.push_str(seg);
                cur_len = seg_len;
            } else {
                // Hard split oversized segment on char boundary.
                let mut buf = String::new();
                let mut blen = 0usize;
                for c in seg.chars() {
                    if blen == max_chars {
                        chunks.push(std::mem::take(&mut buf));
                        blen = 0;
                    }
                    buf.push(c);
                    blen += 1;
                }
                if !buf.is_empty() {
                    current = buf;
                    cur_len = blen;
                }
            }
        }
        remaining = &remaining[next_break..];
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_case_splitter_handles_code_identifiers() {
        assert_eq!(split_camel_case("getUserNameById"), vec!["get", "User", "Name", "By", "Id"]);
        assert_eq!(split_camel_case("HTTPResponseCode"), vec!["HTTP", "Response", "Code"]);
        assert_eq!(split_camel_case("user_name_id"), vec!["user", "_", "name", "_", "id"]);
        assert_eq!(normalize_for_translation("getUserNameById", true), "get user name by id");
        assert_eq!(normalize_for_translation("HTTP_STATUS_CODE", true), "HTTP STATUS CODE");
        assert_eq!(normalize_for_translation("Hello world", true), "Hello world");
    }

    #[test]
    fn pick_word_handles_inclusive_and_exclusive_utf16() {
        let doc = "let αβ = getUserNameById();";
        // "getUserNameById" starts at UTF-16 col 9.
        let (_, inc) = pick_word_at_caret(doc, Position::new(0, 14), false).unwrap();
        assert_eq!(inc, "getUserNameById");
        let (_, exc) = pick_word_at_caret(doc, Position::new(0, 14), true).unwrap();
        assert_eq!(exc, "User");
    }

    #[test]
    fn auto_flip_zh_en_works() {
        assert_eq!(resolve_target_lang("用户名称", "zh-CN", true), "en");
        assert_eq!(resolve_target_lang("user name", "zh-CN", true), "zh-CN");
        assert_eq!(resolve_target_lang("user name", "en", true), "zh-CN");
        assert_eq!(resolve_target_lang("用户名称", "zh-CN", false), "zh-CN");
    }

    #[test]
    fn build_replace_variants_generates_cases() {
        let v = build_replace_variants("user name id");
        let texts: Vec<&str> = v.iter().map(|i| i.text.as_str()).collect();
        assert!(texts.contains(&"userNameId"));
        assert!(texts.contains(&"UserNameId"));
        assert!(texts.contains(&"user_name_id"));
        assert!(texts.contains(&"USER_NAME_ID"));
        assert!(texts.contains(&"user-name-id"));
    }

    #[test]
    fn url_encode_encodes_utf8() {
        assert_eq!(url_encode("hello world!"), "hello%20world%21");
        assert_eq!(url_encode("中文"), "%E4%B8%AD%E6%96%87");
    }
}
