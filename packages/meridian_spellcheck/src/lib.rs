//! Cross-platform native spellcheck backends for Meridian UI.
//!
//! - **Linux**: `libenchant-2` loaded dynamically at runtime via `dlopen`.
//! - **macOS**: `NSSpellChecker` via `AppKit` / `Foundation`.
//! - **Windows**: `ISpellCheckerFactory` / `ISpellChecker` via COM.
//!
//! Every returned range uses **UTF-16 code-unit** offsets so it maps 1:1 to
//! Qt/QML (`QString`, `TextInput`, `TextEdit`) and Dart/Flutter (`String`).

mod languages;
pub mod tokenizer;

pub use languages::{
    check_in_languages, ignore_in_languages, learn_in_languages, suggestions_in_languages,
};

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use std::fmt::Write as _;

/// A misspelled word span in UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Misspelling {
    /// Start offset in UTF-16 code units.
    pub start: usize,
    /// Length in UTF-16 code units.
    pub length: usize,
}

/// Whether a spell checker can check, and why not, for settings and setup
/// help. Never contains checked text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellCheckStatus {
    /// Checking works. `language` is the dictionary an empty language tag
    /// selects, when the backend knows it; `languages` lists the installed ones.
    Ready {
        language: Option<String>,
        languages: Vec<String>,
    },
    /// The platform's spell-check library could not be loaded (Linux:
    /// `libenchant-2`), or the platform has no spell-check service.
    BackendMissing,
    /// The library loaded but reports no dictionaries.
    NoDictionaries,
}

/// Platform spellcheck contract shared by QML and desktop bridges.
pub trait SpellChecker: Send + Sync {
    /// Whether the platform backend has at least one usable dictionary.
    fn is_available(&self) -> bool;

    /// Returns misspelled word ranges (in UTF-16 code units) for `text`.
    /// An empty `language` selects the platform/system default.
    fn check(&self, text: &str, language: &str) -> Vec<Misspelling>;

    /// Returns replacement suggestions for `word`.
    fn suggestions(&self, word: &str, language: &str) -> Vec<String>;

    /// Persists `word` in the user's personal dictionary.
    fn learn(&self, word: &str, language: &str);

    /// Ignores `word` for the current session.
    fn ignore(&self, word: &str, language: &str);

    /// Lists available dictionary language tags.
    fn languages(&self) -> Vec<String>;

    /// Whether checking works and, if not, why. Backends that cannot tell the
    /// reasons apart report [`SpellCheckStatus::BackendMissing`].
    fn status(&self) -> SpellCheckStatus {
        if self.is_available() {
            SpellCheckStatus::Ready {
                language: None,
                languages: self.languages(),
            }
        } else {
            SpellCheckStatus::BackendMissing
        }
    }
}

/// Serializes misspelled ranges to the compact JSON array expected by
/// `MeridianSpellCheck` (`[{"start":0,"length":4}]`).
pub fn misspellings_to_json(ranges: &[Misspelling]) -> String {
    if ranges.is_empty() {
        return "[]".to_string();
    }
    let mut out = String::with_capacity(ranges.len() * 26 + 2);
    out.push('[');
    for (idx, range) in ranges.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"start\":{},\"length\":{}}}",
            range.start, range.length
        );
    }
    out.push(']');
    out
}

/// Native platform spell checker.
pub struct PlatformSpellChecker {
    #[cfg(target_os = "linux")]
    inner: linux::LinuxSpellChecker,
    #[cfg(target_os = "macos")]
    inner: macos::MacosSpellChecker,
    #[cfg(target_os = "windows")]
    inner: windows::WindowsSpellChecker,
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    inner: fallback::FallbackSpellChecker,
}

impl PlatformSpellChecker {
    /// Initializes the platform spell checker. Never fails; if no backend or
    /// dictionary is installed, [`Self::is_available`] returns `false`.
    pub fn new() -> Self {
        #[cfg(target_os = "linux")]
        let inner = linux::LinuxSpellChecker::new();
        #[cfg(target_os = "macos")]
        let inner = macos::MacosSpellChecker::new();
        #[cfg(target_os = "windows")]
        let inner = windows::WindowsSpellChecker::new();
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        let inner = fallback::FallbackSpellChecker::new();

        Self { inner }
    }

    /// Convenience helper for QML bridges: returns `check()` as a JSON array.
    pub fn check_json(&self, text: &str, language: &str) -> String {
        misspellings_to_json(&self.check(text, language))
    }
}

impl Default for PlatformSpellChecker {
    fn default() -> Self {
        Self::new()
    }
}

impl SpellChecker for PlatformSpellChecker {
    fn is_available(&self) -> bool {
        self.inner.is_available()
    }

    fn check(&self, text: &str, language: &str) -> Vec<Misspelling> {
        if text.is_empty() || !self.inner.is_available() {
            return Vec::new();
        }
        self.inner.check(text, language)
    }

    fn suggestions(&self, word: &str, language: &str) -> Vec<String> {
        if word.is_empty() || !self.inner.is_available() {
            return Vec::new();
        }
        self.inner.suggestions(word, language)
    }

    fn learn(&self, word: &str, language: &str) {
        if !word.is_empty() && self.inner.is_available() {
            self.inner.learn(word, language);
        }
    }

    fn ignore(&self, word: &str, language: &str) {
        if !word.is_empty() && self.inner.is_available() {
            self.inner.ignore(word, language);
        }
    }

    fn languages(&self) -> Vec<String> {
        self.inner.languages()
    }

    fn status(&self) -> SpellCheckStatus {
        self.inner.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_serialization_matches_qml_contract() {
        assert_eq!(misspellings_to_json(&[]), "[]");
        assert_eq!(
            misspellings_to_json(&[
                Misspelling {
                    start: 0,
                    length: 4
                },
                Misspelling {
                    start: 9,
                    length: 5
                },
            ]),
            "[{\"start\":0,\"length\":4},{\"start\":9,\"length\":5}]"
        );
    }

    #[test]
    fn platform_checker_initializes_without_panicking() {
        let checker = PlatformSpellChecker::new();
        let _available = checker.is_available();
        let _langs = checker.languages();
        let _res = checker.check("Hello world xyzzyplugh", "");
        let _sug = checker.suggestions("helo", "");
        // The status agrees with availability.
        assert_eq!(
            matches!(checker.status(), SpellCheckStatus::Ready { .. }),
            checker.is_available()
        );
    }
}
