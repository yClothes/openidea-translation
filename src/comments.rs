//! Source-code comment extraction for inline comment translation previews
//! and safe structure-preserving batch replacement.

use openidea_plugin::{Position, Range};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentSpan {
    pub line: u32,
    pub start_u16: u32,
    pub end_u16: u32,
    pub line_end_u16: u32,
    pub prefix: String,
    pub text: String,
    pub suffix: String,
    pub indent: String,
}

impl CommentSpan {
    pub fn content_range(&self) -> Range {
        Range::new(
            Position::new(self.line, self.start_u16),
            Position::new(self.line, self.end_u16),
        )
    }

    pub fn eol_range(&self) -> Range {
        Range::new(
            Position::new(self.line, self.line_end_u16),
            Position::new(self.line, self.line_end_u16),
        )
    }
}

fn utf16_len(s: &str) -> u32 {
    s.chars().map(|c| c.len_utf16() as u32).sum()
}

fn uses_hash_comments(language: &str) -> bool {
    matches!(
        language.to_ascii_lowercase().as_str(),
        "python" | "py" | "shell" | "bash" | "sh" | "zsh" | "yaml" | "yml" | "toml" | "ruby" | "rb" | "dockerfile" | "makefile" | "r" | "perl"
    )
}

fn uses_dash_comments(language: &str) -> bool {
    matches!(language.to_ascii_lowercase().as_str(), "sql" | "lua" | "haskell")
}

/// Finds a line comment marker (`//`, `#`, `--`) outside string literals.
fn find_marker_outside_strings(line: &str, marker: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mbytes = marker.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(mbytes) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Extracts translatable comments within `line_range` (inclusive start, inclusive end).
/// Supports `//`, `///`, `//!`, `#`, `--`, `/* ... */`, `/** ... */`, and `<!-- ... -->`.
pub fn extract_comments(
    doc_text: &str,
    language: &str,
    start_line: usize,
    end_line: usize,
    max_items: usize,
) -> Vec<CommentSpan> {
    let hash_mode = uses_hash_comments(language);
    let dash_mode = uses_dash_comments(language);
    let mut out = Vec::new();
    let mut in_block = false;
    let mut in_html_block = false;

    for (line_idx, raw_line) in doc_text.split('\n').enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let line_u16 = utf16_len(line);
        let within = line_idx >= start_line && line_idx <= end_line;

        if in_html_block {
            let trimmed = line.trim_start();
            let indent_len = line.len() - trimmed.len();
            let indent = &line[..indent_len];
            if let Some(end_pos) = trimmed.find("-->") {
                let inner = &trimmed[..end_pos];
                let clean = inner.trim();
                if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                    let lead = inner.len() - inner.trim_start().len();
                    let trail = inner.trim_end().len();
                    out.push(CommentSpan {
                        line: line_idx as u32,
                        start_u16: utf16_len(&line[..indent_len + lead]),
                        end_u16: utf16_len(&line[..indent_len + trail]),
                        line_end_u16: line_u16,
                        prefix: String::new(),
                        text: clean.to_owned(),
                        suffix: " -->".to_owned(),
                        indent: indent.to_owned(),
                    });
                }
                in_html_block = false;
            } else if within && !trimmed.trim().is_empty() && trimmed.chars().any(char::is_alphabetic) {
                let lead = trimmed.len() - trimmed.trim_start().len();
                out.push(CommentSpan {
                    line: line_idx as u32,
                    start_u16: utf16_len(&line[..indent_len + lead]),
                    end_u16: utf16_len(line.trim_end()),
                    line_end_u16: line_u16,
                    prefix: String::new(),
                    text: trimmed.trim().to_owned(),
                    suffix: String::new(),
                    indent: indent.to_owned(),
                });
            }
            if out.len() >= max_items {
                break;
            }
            continue;
        }

        if in_block {
            let trimmed = line.trim_start();
            let indent_len = line.len() - trimmed.len();
            let indent = &line[..indent_len];
            let (body_offset, body_after_star) = if let Some(rest) = trimmed.strip_prefix('*') {
                if !rest.starts_with('/') {
                    let ws = rest.len() - rest.trim_start().len();
                    (indent_len + 1 + ws, &rest[ws..])
                } else {
                    (indent_len, trimmed)
                }
            } else {
                (indent_len, trimmed)
            };

            if let Some(end_rel) = body_after_star.find("*/") {
                let inner = &body_after_star[..end_rel];
                let clean = inner.trim();
                if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                    let trail = inner.trim_end().len();
                    out.push(CommentSpan {
                        line: line_idx as u32,
                        start_u16: utf16_len(&line[..body_offset]),
                        end_u16: utf16_len(&line[..body_offset + trail]),
                        line_end_u16: line_u16,
                        prefix: "* ".to_owned(),
                        text: clean.to_owned(),
                        suffix: String::new(),
                        indent: indent.to_owned(),
                    });
                }
                in_block = false;
            } else {
                let clean = body_after_star.trim();
                if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) && !clean.starts_with('@') {
                    out.push(CommentSpan {
                        line: line_idx as u32,
                        start_u16: utf16_len(&line[..body_offset]),
                        end_u16: utf16_len(line.trim_end()),
                        line_end_u16: line_u16,
                        prefix: "* ".to_owned(),
                        text: clean.to_owned(),
                        suffix: String::new(),
                        indent: indent.to_owned(),
                    });
                }
            }
            if out.len() >= max_items {
                break;
            }
            continue;
        }

        // Single-line or opening HTML comment <!-- ... -->
        if let Some(pos) = find_marker_outside_strings(line, "<!--") {
            let after = &line[pos + 4..];
            if let Some(end_rel) = after.find("-->") {
                let inner = &after[..end_rel];
                let clean = inner.trim();
                if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                    let lead = inner.len() - inner.trim_start().len();
                    let trail = inner.trim_end().len();
                    out.push(CommentSpan {
                        line: line_idx as u32,
                        start_u16: utf16_len(&line[..pos + 4 + lead]),
                        end_u16: utf16_len(&line[..pos + 4 + trail]),
                        line_end_u16: line_u16,
                        prefix: "<!-- ".to_owned(),
                        text: clean.to_owned(),
                        suffix: " -->".to_owned(),
                        indent: line[..line.len() - line.trim_start().len()].to_owned(),
                    });
                }
            } else {
                in_html_block = true;
                let clean = after.trim();
                if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                    let lead = after.len() - after.trim_start().len();
                    out.push(CommentSpan {
                        line: line_idx as u32,
                        start_u16: utf16_len(&line[..pos + 4 + lead]),
                        end_u16: utf16_len(line.trim_end()),
                        line_end_u16: line_u16,
                        prefix: "<!-- ".to_owned(),
                        text: clean.to_owned(),
                        suffix: String::new(),
                        indent: line[..line.len() - line.trim_start().len()].to_owned(),
                    });
                }
            }
            if out.len() >= max_items {
                break;
            }
            continue;
        }

        // Single-line or opening C-style block comment /* ... */
        if !hash_mode {
            if let Some(pos) = find_marker_outside_strings(line, "/*") {
                let after_open = &line[pos + 2..];
                let opener_len = if after_open.starts_with('*') || after_open.starts_with('!') { 3 } else { 2 };
                let after = &line[pos + opener_len..];
                let prefix = line[pos..pos + opener_len].to_owned() + " ";
                if let Some(end_rel) = after.find("*/") {
                    let inner = &after[..end_rel];
                    let clean = inner.trim();
                    if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                        let lead = inner.len() - inner.trim_start().len();
                        let trail = inner.trim_end().len();
                        out.push(CommentSpan {
                            line: line_idx as u32,
                            start_u16: utf16_len(&line[..pos + opener_len + lead]),
                            end_u16: utf16_len(&line[..pos + opener_len + trail]),
                            line_end_u16: line_u16,
                            prefix,
                            text: clean.to_owned(),
                            suffix: " */".to_owned(),
                            indent: line[..line.len() - line.trim_start().len()].to_owned(),
                        });
                    }
                } else {
                    in_block = true;
                    let clean = after.trim();
                    if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                        let lead = after.len() - after.trim_start().len();
                        out.push(CommentSpan {
                            line: line_idx as u32,
                            start_u16: utf16_len(&line[..pos + opener_len + lead]),
                            end_u16: utf16_len(line.trim_end()),
                            line_end_u16: line_u16,
                            prefix,
                            text: clean.to_owned(),
                            suffix: String::new(),
                            indent: line[..line.len() - line.trim_start().len()].to_owned(),
                        });
                    }
                }
                if out.len() >= max_items {
                    break;
                }
                continue;
            }
        }

        // Line comment (`//`, `///`, `//!`, `#`, `--`).
        let marker_pos = if hash_mode {
            find_marker_outside_strings(line, "#").map(|p| (p, 1))
        } else if dash_mode {
            find_marker_outside_strings(line, "--").map(|p| (p, 2))
        } else {
            find_marker_outside_strings(line, "//").map(|p| {
                let rest = &line[p + 2..];
                let extra = if rest.starts_with('/') || rest.starts_with('!') { 1 } else { 0 };
                (p, 2 + extra)
            })
        };

        if let Some((pos, mlen)) = marker_pos {
            // Skip shebang `#!/usr/bin/...`
            if hash_mode && line_idx == 0 && line[pos..].starts_with("#!") {
                continue;
            }
            let after = &line[pos + mlen..];
            let clean = after.trim();
            if within && !clean.is_empty() && clean.chars().any(char::is_alphabetic) {
                let lead = after.len() - after.trim_start().len();
                let prefix_str = line[pos..pos + mlen].to_owned() + " ";
                out.push(CommentSpan {
                    line: line_idx as u32,
                    start_u16: utf16_len(&line[..pos + mlen + lead]),
                    end_u16: utf16_len(line.trim_end()),
                    line_end_u16: line_u16,
                    prefix: prefix_str,
                    text: clean.to_owned(),
                    suffix: String::new(),
                    indent: line[..line.len() - line.trim_start().len()].to_owned(),
                });
            }
        }

        if out.len() >= max_items {
            break;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_line_and_block_comments_skipping_strings() {
        let code = r#"
let url = "https://example.com"; // Fetch remote config
/// Document summary
/**
 * Parse payload safely
 */
fn main() {}
"#;
        let comments = extract_comments(code, "rust", 0, 20, 50);
        let texts: Vec<&str> = comments.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, vec!["Fetch remote config", "Document summary", "Parse payload safely"]);
    }

    #[test]
    fn extracts_python_hash_comments_ignoring_shebang() {
        let code = "#!/usr/bin/env python3\n# Load user profile\nx = '# not a comment'\n";
        let comments = extract_comments(code, "python", 0, 10, 50);
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].text, "Load user profile");
    }
}
