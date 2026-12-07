//! Word tokenizer producing UTF-16 code-unit spans matching Qt/QML text positions.
//!
//! Filters out URLs, email addresses, numbers, hex hashes, short ALL-CAPS
//! acronyms and `camelCase` / `snake_case` identifiers so prose spellcheck does not
//! flag code or technical tokens.

/// A word token extracted from source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token<'a> {
    /// The word slice in the original UTF-8 text.
    pub word: &'a str,
    /// Start offset in UTF-8 bytes.
    pub byte_start: usize,
    /// End offset in UTF-8 bytes (exclusive).
    pub byte_end: usize,
    /// Start offset in UTF-16 code units (matches `QString` / QML indices).
    pub utf16_start: usize,
    /// Length in UTF-16 code units.
    pub utf16_len: usize,
}

/// Converts a UTF-8 byte offset to a UTF-16 code-unit offset within `text`.
pub fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(text.len());
    text[..clamped].encode_utf16().count()
}

/// Extracts spellcheckable word tokens from `text` with exact UTF-16 offsets.
pub fn tokenize(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut utf16_pos = 0usize;
    let mut chars = text.char_indices().peekable();

    while let Some(&(byte_idx, ch)) = chars.peek() {
        if is_non_space_skip_start(text, byte_idx) {
            // Skip entire whitespace-delimited run (URL, email, path, etc.).
            while let Some(&(_, c)) = chars.peek() {
                if c.is_whitespace() || c == '\u{FFFC}' {
                    break;
                }
                utf16_pos += c.len_utf16();
                chars.next();
            }
            continue;
        }

        if is_word_start(ch) {
            let word_byte_start = byte_idx;
            let word_utf16_start = utf16_pos;
            let mut word_byte_end = byte_idx;
            let mut word_utf16_end = utf16_pos;
            let mut has_digit = false;
            let mut has_underscore = false;

            while let Some(&(idx, c)) = chars.peek() {
                if c.is_alphabetic() {
                    word_byte_end = idx + c.len_utf8();
                    utf16_pos += c.len_utf16();
                    word_utf16_end = utf16_pos;
                    chars.next();
                } else if c.is_numeric() {
                    has_digit = true;
                    word_byte_end = idx + c.len_utf8();
                    utf16_pos += c.len_utf16();
                    word_utf16_end = utf16_pos;
                    chars.next();
                } else if c == '_' {
                    has_underscore = true;
                    word_byte_end = idx + c.len_utf8();
                    utf16_pos += c.len_utf16();
                    word_utf16_end = utf16_pos;
                    chars.next();
                } else if is_internal_joiner(c) {
                    // Only include apostrophe/hyphen if immediately followed by a letter.
                    let next_byte = idx + c.len_utf8();
                    if text[next_byte..]
                        .chars()
                        .next()
                        .is_some_and(char::is_alphabetic)
                    {
                        word_byte_end = next_byte;
                        utf16_pos += c.len_utf16();
                        word_utf16_end = utf16_pos;
                        chars.next();
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }

            let word = &text[word_byte_start..word_byte_end];
            if !has_digit && !has_underscore && should_check_word(word) {
                tokens.push(Token {
                    word,
                    byte_start: word_byte_start,
                    byte_end: word_byte_end,
                    utf16_start: word_utf16_start,
                    utf16_len: word_utf16_end - word_utf16_start,
                });
            }
        } else {
            utf16_pos += ch.len_utf16();
            chars.next();
        }
    }

    tokens
}

fn is_word_start(ch: char) -> bool {
    ch.is_alphabetic()
}

fn is_internal_joiner(ch: char) -> bool {
    matches!(ch, '\'' | '\u{2019}' | '-')
}

/// Returns true if the whitespace-delimited token starting at `byte_idx` is a
/// URL, email address, file path or git-style reference that should be skipped.
fn is_non_space_skip_start(text: &str, byte_idx: usize) -> bool {
    // Only check at the start of a whitespace/punctuation-delimited run.
    if byte_idx > 0 {
        let prev = text[..byte_idx].chars().next_back();
        if let Some(p) = prev {
            if !p.is_whitespace() && !matches!(p, '(' | '[' | '{' | '<' | '"' | '\'' | '\u{FFFC}') {
                return false;
            }
        }
    }
    let rest = &text[byte_idx..];
    let run_end = rest
        .find(|c: char| c.is_whitespace() || c == '\u{FFFC}')
        .unwrap_or(rest.len());
    let run = &rest[..run_end];
    if run.is_empty() {
        return false;
    }
    let lower = run.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("ftp://")
        || lower.starts_with("www.")
    {
        return true;
    }
    // Email address: something@something.tld
    if let Some(at) = run.find('@') {
        if at > 0 && run[at + 1..].contains('.') {
            return true;
        }
    }
    // File path like /usr/bin or src/main.rs or ./foo
    run.starts_with('/') || run.starts_with("./") || run.starts_with("../")
}

/// Filters out single letters, short ALL-CAPS acronyms and camelCase identifiers.
pub fn should_check_word(word: &str) -> bool {
    let char_count = word.chars().count();
    if char_count <= 1 {
        return false;
    }
    // Skip ALL-CAPS acronyms (e.g. HTTP, JSON, QML, UTF, API).
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() {
        return false;
    }
    if letters.len() <= 5 && letters.iter().all(|c| c.is_uppercase()) {
        return false;
    }
    // Skip camelCase / PascalCase code identifiers (lowercase followed by uppercase,
    // e.g. `camelCase`, `MailLama`, `GitLama`, `QSyntaxHighlighter`).
    let mut prev_lower = false;
    for c in &letters {
        if prev_lower && c.is_uppercase() {
            return false;
        }
        prev_lower = c.is_lowercase();
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_handle_emojis_and_umlauts() {
        // "😀" is 4 UTF-8 bytes and 2 UTF-16 code units.
        let text = "😀 Grüße helo";
        let tokens = tokenize(text);
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].word, "Grüße");
        assert_eq!(tokens[0].utf16_start, 3);
        assert_eq!(tokens[0].utf16_len, 5);
        assert_eq!(tokens[1].word, "helo");
        assert_eq!(tokens[1].utf16_start, 9);
        assert_eq!(tokens[1].utf16_len, 4);
    }

    #[test]
    fn skips_urls_emails_acronyms_and_code_identifiers() {
        let text = "Check https://example.com/helo and user@domain.org for HTTP camelCase snake_case v2foo wrld.";
        let tokens = tokenize(text);
        let words: Vec<&str> = tokens.iter().map(|t| t.word).collect();
        assert_eq!(words, vec!["Check", "and", "for", "wrld"]);
    }

    #[test]
    fn keeps_contractions_and_hyphens() {
        let text = "don't well-known 'quoted'";
        let tokens = tokenize(text);
        let words: Vec<&str> = tokens.iter().map(|t| t.word).collect();
        assert_eq!(words, vec!["don't", "well-known", "quoted"]);
    }
}
