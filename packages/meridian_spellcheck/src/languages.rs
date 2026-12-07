//! Checking against several dictionaries at once, for people who write in
//! more than one language.
//!
//! A word counts as spelled correctly when any of the languages accepts it,
//! so mixed English and German text flags only real typos. An empty language
//! list checks with the platform default (the empty language tag).

use crate::{Misspelling, SpellChecker};
use std::collections::HashSet;

/// The language tags to ask: `languages`, or the platform default when empty.
fn tags<'a>(languages: &'a [&'a str]) -> &'a [&'a str] {
    if languages.is_empty() {
        &[""]
    } else {
        languages
    }
}

fn overlaps(a: &Misspelling, b: &Misspelling) -> bool {
    a.start < b.start + b.length && b.start < a.start + a.length
}

/// Ranges of `text` that every one of `languages` reports misspelled, in the
/// first language's order. Ranges match when they overlap, so backends that
/// split a word differently per language still agree.
pub fn check_in_languages<C: SpellChecker + ?Sized>(
    checker: &C,
    text: &str,
    languages: &[&str],
) -> Vec<Misspelling> {
    let tags = tags(languages);
    let mut flagged = checker.check(text, tags[0]);
    for language in &tags[1..] {
        if flagged.is_empty() {
            break;
        }
        let other = checker.check(text, language);
        flagged.retain(|range| other.iter().any(|candidate| overlaps(range, candidate)));
    }
    flagged
}

/// Suggestions for `word` from every one of `languages`, taking each
/// language's best in turn and leaving out repeats.
pub fn suggestions_in_languages<C: SpellChecker + ?Sized>(
    checker: &C,
    word: &str,
    languages: &[&str],
) -> Vec<String> {
    let lists: Vec<Vec<String>> = tags(languages)
        .iter()
        .map(|language| checker.suggestions(word, language))
        .collect();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    let mut merged = Vec::new();
    for index in 0..longest {
        for list in &lists {
            if let Some(candidate) = list.get(index) {
                if seen.insert(candidate.as_str()) {
                    merged.push(candidate.clone());
                }
            }
        }
    }
    merged
}

/// Adds `word` to the personal dictionary of each of `languages`, so it stays
/// known when the user later checks with only some of them.
pub fn learn_in_languages<C: SpellChecker + ?Sized>(checker: &C, word: &str, languages: &[&str]) {
    for language in tags(languages) {
        checker.learn(word, language);
    }
}

/// Ignores `word` in each of `languages` for the session.
pub fn ignore_in_languages<C: SpellChecker + ?Sized>(checker: &C, word: &str, languages: &[&str]) {
    for language in tags(languages) {
        checker.ignore(word, language);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Knows a few words per language; records learn and ignore calls.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
    }

    fn known(language: &str) -> &'static [&'static str] {
        match language {
            "en" | "" => &["the", "house", "is", "red"],
            "de" => &["das", "haus", "ist", "rot", "is"],
            _ => &[],
        }
    }

    impl SpellChecker for Fake {
        fn is_available(&self) -> bool {
            true
        }
        fn check(&self, text: &str, language: &str) -> Vec<Misspelling> {
            let mut out = Vec::new();
            let mut start = 0;
            for word in text.split(' ') {
                if !known(language).contains(&word.to_lowercase().as_str()) {
                    out.push(Misspelling {
                        start,
                        length: word.len(),
                    });
                }
                start += word.len() + 1;
            }
            out
        }
        fn suggestions(&self, word: &str, language: &str) -> Vec<String> {
            vec![
                format!("{word}-{language}-1"),
                "shared".to_owned(),
                format!("{word}-{language}-2"),
            ]
        }
        fn learn(&self, word: &str, language: &str) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("learn {word} {language}"));
        }
        fn ignore(&self, word: &str, language: &str) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("ignore {word} {language}"));
        }
        fn languages(&self) -> Vec<String> {
            vec!["en".to_owned(), "de".to_owned()]
        }
    }

    #[test]
    fn a_word_any_language_knows_is_not_flagged() {
        let fake = Fake::default();
        // "the house ist rot xqz": only xqz is unknown to both.
        let text = "the house ist rot xqz";
        assert_eq!(fake.check(text, "en").len(), 3);
        assert_eq!(
            check_in_languages(&fake, text, &["en", "de"]),
            vec![Misspelling {
                start: 18,
                length: 3
            }]
        );
    }

    #[test]
    fn no_languages_checks_with_the_default() {
        let fake = Fake::default();
        assert_eq!(
            check_in_languages(&fake, "the haus", &[]),
            fake.check("the haus", "")
        );
    }

    #[test]
    fn suggestions_interleave_without_repeats() {
        let fake = Fake::default();
        assert_eq!(
            suggestions_in_languages(&fake, "hous", &["en", "de"]),
            vec!["hous-en-1", "hous-de-1", "shared", "hous-en-2", "hous-de-2"]
        );
    }

    #[test]
    fn learn_and_ignore_reach_every_language() {
        let fake = Fake::default();
        learn_in_languages(&fake, "GitLama", &["en", "de"]);
        ignore_in_languages(&fake, "xqz", &[]);
        assert_eq!(
            *fake.calls.lock().unwrap(),
            vec!["learn GitLama en", "learn GitLama de", "ignore xqz "]
        );
    }

    #[test]
    fn checking_works_through_a_trait_object() {
        let boxed: Box<dyn SpellChecker> = Box::new(Fake::default());
        assert_eq!(
            check_in_languages(boxed.as_ref(), "das haus", &["de"]),
            Vec::new()
        );
    }
}
