//! Windows spellcheck backend using `ISpellCheckerFactory` / `ISpellChecker`
//! (Windows 8+ COM Spell Checking API).

use std::collections::HashSet;
use std::sync::Mutex;

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::S_OK;
use windows::Win32::Globalization::{
    GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};

use crate::tokenizer::tokenize;
use crate::{Misspelling, SpellChecker};

struct ComGuard {
    uninitialize: bool,
}

impl ComGuard {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            uninitialize: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

fn create_factory() -> Option<ISpellCheckerFactory> {
    unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok() }
}

fn user_default_locale() -> Option<String> {
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
    if len <= 1 {
        return None;
    }
    String::from_utf16(&buf[..(len as usize - 1)]).ok()
}

fn normalize_bcp47(lang: &str) -> String {
    lang.trim().replace('_', "-")
}

fn open_checker(factory: &ISpellCheckerFactory, language: &str) -> Option<ISpellChecker> {
    let mut candidates = Vec::new();
    let requested = normalize_bcp47(language);
    if !requested.is_empty() {
        candidates.push(requested.clone());
        if let Some((base, _)) = requested.split_once('-') {
            candidates.push(base.to_string());
        }
    }
    if let Some(sys) = user_default_locale() {
        candidates.push(sys.clone());
        if let Some((base, _)) = sys.split_once('-') {
            candidates.push(base.to_string());
        }
    }
    candidates.push("en-US".to_string());
    candidates.push("en".to_string());

    for tag in candidates {
        let h = HSTRING::from(tag);
        if let Ok(supported) = unsafe { factory.IsSupported(&h) } {
            if supported.as_bool() {
                if let Ok(checker) = unsafe { factory.CreateSpellChecker(&h) } {
                    return Some(checker);
                }
            }
        }
    }
    None
}

pub struct WindowsSpellChecker {
    available: bool,
    session_ignored: Mutex<HashSet<String>>,
}

impl WindowsSpellChecker {
    pub fn new() -> Self {
        let _com = ComGuard::enter();
        let available = create_factory()
            .and_then(|f| open_checker(&f, ""))
            .is_some();
        Self {
            available,
            session_ignored: Mutex::new(HashSet::new()),
        }
    }
}

impl SpellChecker for WindowsSpellChecker {
    fn is_available(&self) -> bool {
        self.available
    }

    fn check(&self, text: &str, language: &str) -> Vec<Misspelling> {
        let _com = ComGuard::enter();
        let Some(factory) = create_factory() else {
            return Vec::new();
        };
        let Some(checker) = open_checker(&factory, language) else {
            return Vec::new();
        };
        let ignored = self.session_ignored.lock().ok();
        let mut misspellings = Vec::new();
        for token in tokenize(text) {
            if ignored
                .as_ref()
                .is_some_and(|set| set.contains(&token.word.to_lowercase()))
            {
                continue;
            }
            let h = HSTRING::from(token.word);
            let Ok(errors) = (unsafe { checker.Check(&h) }) else {
                continue;
            };
            // `Next` returns S_FALSE with no error when the word is spelled
            // correctly; only a returned error marks it.
            let mut error = None;
            let hr = unsafe { errors.Next(&mut error) };
            if hr == S_OK && error.is_some() {
                misspellings.push(Misspelling {
                    start: token.utf16_start,
                    length: token.utf16_len,
                });
            }
        }
        misspellings
    }

    fn suggestions(&self, word: &str, language: &str) -> Vec<String> {
        let _com = ComGuard::enter();
        let Some(factory) = create_factory() else {
            return Vec::new();
        };
        let Some(checker) = open_checker(&factory, language) else {
            return Vec::new();
        };
        let h = HSTRING::from(word);
        let Ok(enum_strings) = (unsafe { checker.Suggest(&h) }) else {
            return Vec::new();
        };
        let mut results = Vec::new();
        loop {
            let mut raw = [PWSTR::null(); 1];
            let mut fetched = 0u32;
            let hr = unsafe { enum_strings.Next(&mut raw, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            if !raw[0].is_null() {
                if let Ok(s) = unsafe { raw[0].to_string() } {
                    results.push(s);
                }
                unsafe { CoTaskMemFree(Some(raw[0].0.cast())) };
            }
        }
        results
    }

    fn learn(&self, word: &str, language: &str) {
        let _com = ComGuard::enter();
        let Some(factory) = create_factory() else {
            return;
        };
        let Some(checker) = open_checker(&factory, language) else {
            return;
        };
        let h = HSTRING::from(word);
        let _ = unsafe { checker.Add(&h) };
    }

    fn ignore(&self, word: &str, language: &str) {
        if let Ok(mut set) = self.session_ignored.lock() {
            set.insert(word.to_lowercase());
        }
        let _com = ComGuard::enter();
        let Some(factory) = create_factory() else {
            return;
        };
        let Some(checker) = open_checker(&factory, language) else {
            return;
        };
        let h = HSTRING::from(word);
        let _ = unsafe { checker.Ignore(&h) };
    }

    fn languages(&self) -> Vec<String> {
        let _com = ComGuard::enter();
        let Some(factory) = create_factory() else {
            return Vec::new();
        };
        let Ok(enum_strings) = (unsafe { factory.SupportedLanguages() }) else {
            return Vec::new();
        };
        let mut results = Vec::new();
        loop {
            let mut raw = [PWSTR::null(); 1];
            let mut fetched = 0u32;
            let hr = unsafe { enum_strings.Next(&mut raw, Some(&mut fetched)) };
            if hr.is_err() || fetched == 0 {
                break;
            }
            if !raw[0].is_null() {
                if let Ok(s) = unsafe { raw[0].to_string() } {
                    results.push(s);
                }
                unsafe { CoTaskMemFree(Some(raw[0].0.cast())) };
            }
        }
        results
    }
}
