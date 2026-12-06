//! No-op fallback backend for unsupported targets.

use crate::{Misspelling, SpellChecker};

pub struct FallbackSpellChecker;

impl FallbackSpellChecker {
    pub fn new() -> Self {
        Self
    }
}

impl SpellChecker for FallbackSpellChecker {
    fn is_available(&self) -> bool {
        false
    }

    fn check(&self, _text: &str, _language: &str) -> Vec<Misspelling> {
        Vec::new()
    }

    fn suggestions(&self, _word: &str, _language: &str) -> Vec<String> {
        Vec::new()
    }

    fn learn(&self, _word: &str, _language: &str) {}

    fn ignore(&self, _word: &str, _language: &str) {}

    fn languages(&self) -> Vec<String> {
        Vec::new()
    }
}
