//! Linux spellcheck backend loading `libenchant-2` dynamically at runtime.
//!
//! No build-time link dependency on `libenchant-2` is required. If `libenchant-2`
//! or dictionaries are absent on the host, the backend reports
//! `is_available() == false` and all operations become safe no-ops.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::Mutex;

use crate::tokenizer::tokenize;
use crate::{Misspelling, SpellCheckStatus, SpellChecker};

#[repr(C)]
struct EnchantBroker {
    _private: [u8; 0],
}

#[repr(C)]
struct EnchantDict {
    _private: [u8; 0],
}

type DictDescribeFn = unsafe extern "C" fn(
    lang_tag: *const c_char,
    provider_name: *const c_char,
    provider_desc: *const c_char,
    provider_file: *const c_char,
    user_data: *mut c_void,
);

type BrokerInitFn = unsafe extern "C" fn() -> *mut EnchantBroker;
type BrokerFreeFn = unsafe extern "C" fn(*mut EnchantBroker);
type BrokerRequestDictFn =
    unsafe extern "C" fn(*mut EnchantBroker, *const c_char) -> *mut EnchantDict;
type BrokerFreeDictFn = unsafe extern "C" fn(*mut EnchantBroker, *mut EnchantDict);
type BrokerDictExistsFn = unsafe extern "C" fn(*mut EnchantBroker, *const c_char) -> c_int;
type BrokerListDictsFn = unsafe extern "C" fn(*mut EnchantBroker, DictDescribeFn, *mut c_void);
type DictCheckFn = unsafe extern "C" fn(*mut EnchantDict, *const c_char, isize) -> c_int;
type DictSuggestFn =
    unsafe extern "C" fn(*mut EnchantDict, *const c_char, isize, *mut usize) -> *mut *mut c_char;
type DictFreeStringListFn = unsafe extern "C" fn(*mut EnchantDict, *mut *mut c_char);
type DictAddFn = unsafe extern "C" fn(*mut EnchantDict, *const c_char, isize);
type DictAddToSessionFn = unsafe extern "C" fn(*mut EnchantDict, *const c_char, isize);

struct EnchantApi {
    _handle: *mut c_void,
    broker_init: BrokerInitFn,
    broker_free: BrokerFreeFn,
    broker_request_dict: BrokerRequestDictFn,
    broker_free_dict: BrokerFreeDictFn,
    broker_dict_exists: BrokerDictExistsFn,
    broker_list_dicts: BrokerListDictsFn,
    dict_check: DictCheckFn,
    dict_suggest: DictSuggestFn,
    dict_free_string_list: DictFreeStringListFn,
    dict_add: DictAddFn,
    dict_add_to_session: DictAddToSessionFn,
}

unsafe fn load_symbol<T>(handle: *mut c_void, name: &[u8]) -> Option<T> {
    let sym = libc::dlsym(handle, name.as_ptr().cast::<c_char>());
    if sym.is_null() {
        return None;
    }
    Some(std::mem::transmute_copy::<*mut c_void, T>(&sym))
}

impl EnchantApi {
    fn load() -> Option<Self> {
        const CANDIDATES: &[&[u8]] = &[
            b"libenchant-2.so.2\0",
            b"libenchant-2.so\0",
            b"libenchant.so.1\0",
        ];
        for candidate in CANDIDATES {
            let handle = unsafe {
                libc::dlopen(
                    candidate.as_ptr().cast::<c_char>(),
                    libc::RTLD_NOW | libc::RTLD_LOCAL,
                )
            };
            if handle.is_null() {
                continue;
            }
            let api = unsafe {
                Some(Self {
                    _handle: handle,
                    broker_init: load_symbol(handle, b"enchant_broker_init\0")?,
                    broker_free: load_symbol(handle, b"enchant_broker_free\0")?,
                    broker_request_dict: load_symbol(handle, b"enchant_broker_request_dict\0")?,
                    broker_free_dict: load_symbol(handle, b"enchant_broker_free_dict\0")?,
                    broker_dict_exists: load_symbol(handle, b"enchant_broker_dict_exists\0")?,
                    broker_list_dicts: load_symbol(handle, b"enchant_broker_list_dicts\0")?,
                    dict_check: load_symbol(handle, b"enchant_dict_check\0")?,
                    dict_suggest: load_symbol(handle, b"enchant_dict_suggest\0")?,
                    dict_free_string_list: load_symbol(handle, b"enchant_dict_free_string_list\0")?,
                    dict_add: load_symbol(handle, b"enchant_dict_add\0")?,
                    dict_add_to_session: load_symbol(handle, b"enchant_dict_add_to_session\0")?,
                })
            };
            if api.is_some() {
                return api;
            }
            unsafe {
                libc::dlclose(handle);
            }
        }
        None
    }
}

struct EnchantState {
    api: EnchantApi,
    broker: *mut EnchantBroker,
    dicts: HashMap<String, *mut EnchantDict>,
    available_languages: Vec<String>,
    default_language: Option<String>,
}

// SAFETY: All access to `EnchantBroker` and `EnchantDict` pointers is serialized
// through `Mutex<Option<EnchantState>>`.
unsafe impl Send for EnchantState {}

impl Drop for EnchantState {
    fn drop(&mut self) {
        for (_, dict) in self.dicts.drain() {
            if !dict.is_null() {
                unsafe { (self.api.broker_free_dict)(self.broker, dict) };
            }
        }
        if !self.broker.is_null() {
            unsafe { (self.api.broker_free)(self.broker) };
        }
    }
}

unsafe extern "C" fn collect_lang_callback(
    lang_tag: *const c_char,
    _provider_name: *const c_char,
    _provider_desc: *const c_char,
    _provider_file: *const c_char,
    user_data: *mut c_void,
) {
    if lang_tag.is_null() || user_data.is_null() {
        return;
    }
    let langs = &mut *user_data.cast::<Vec<String>>();
    if let Ok(tag) = CStr::from_ptr(lang_tag).to_str() {
        let owned = tag.to_string();
        if !langs.contains(&owned) {
            langs.push(owned);
        }
    }
}

fn normalize_locale_tag(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .replace('-', "_");
    base
}

fn detect_system_locale_candidates() -> Vec<String> {
    let mut candidates = Vec::new();
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            let norm = normalize_locale_tag(&val);
            if !norm.is_empty() && norm != "C" && norm != "POSIX" {
                candidates.push(norm.clone());
                if let Some((lang, _)) = norm.split_once('_') {
                    candidates.push(lang.to_string());
                }
            }
        }
    }
    candidates.push("en_US".to_string());
    candidates.push("en".to_string());
    candidates
}

impl EnchantState {
    fn init() -> Result<Self, SpellCheckStatus> {
        let api = EnchantApi::load().ok_or(SpellCheckStatus::BackendMissing)?;
        let broker = unsafe { (api.broker_init)() };
        if broker.is_null() {
            return Err(SpellCheckStatus::BackendMissing);
        }
        let mut available_languages = Vec::new();
        unsafe {
            (api.broker_list_dicts)(
                broker,
                collect_lang_callback,
                std::ptr::addr_of_mut!(available_languages).cast::<c_void>(),
            );
        }
        if available_languages.is_empty() {
            unsafe { (api.broker_free)(broker) };
            return Err(SpellCheckStatus::NoDictionaries);
        }
        available_languages.sort();

        let mut default_language = None;
        for candidate in detect_system_locale_candidates() {
            if let Ok(c_tag) = CString::new(candidate.as_str()) {
                if unsafe { (api.broker_dict_exists)(broker, c_tag.as_ptr()) } != 0 {
                    default_language = Some(candidate);
                    break;
                }
            }
        }
        if default_language.is_none() {
            default_language = available_languages.first().cloned();
        }

        Ok(Self {
            api,
            broker,
            dicts: HashMap::new(),
            available_languages,
            default_language,
        })
    }

    fn resolve_language(&self, requested: &str) -> Option<String> {
        let norm = normalize_locale_tag(requested);
        if !norm.is_empty() {
            if let Ok(c_tag) = CString::new(norm.as_str()) {
                if unsafe { (self.api.broker_dict_exists)(self.broker, c_tag.as_ptr()) } != 0 {
                    return Some(norm);
                }
            }
            if let Some((lang, _)) = norm.split_once('_') {
                if let Ok(c_tag) = CString::new(lang) {
                    if unsafe { (self.api.broker_dict_exists)(self.broker, c_tag.as_ptr()) } != 0 {
                        return Some(lang.to_string());
                    }
                }
            }
        }
        self.default_language.clone()
    }

    fn dict_for(&mut self, language: &str) -> Option<*mut EnchantDict> {
        let tag = self.resolve_language(language)?;
        if let Some(&dict) = self.dicts.get(&tag) {
            return Some(dict);
        }
        let c_tag = CString::new(tag.as_str()).ok()?;
        let dict = unsafe { (self.api.broker_request_dict)(self.broker, c_tag.as_ptr()) };
        if dict.is_null() {
            return None;
        }
        self.dicts.insert(tag, dict);
        Some(dict)
    }
}

pub struct LinuxSpellChecker {
    state: Mutex<Option<EnchantState>>,
    available: bool,
    failure: Option<SpellCheckStatus>,
}

impl LinuxSpellChecker {
    pub fn new() -> Self {
        let (state, failure) = match EnchantState::init() {
            Ok(state) => (Some(state), None),
            Err(failure) => (None, Some(failure)),
        };
        Self {
            available: state.is_some(),
            state: Mutex::new(state),
            failure,
        }
    }
}

impl SpellChecker for LinuxSpellChecker {
    fn is_available(&self) -> bool {
        self.available
    }

    fn check(&self, text: &str, language: &str) -> Vec<Misspelling> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let Some(state) = guard.as_mut() else {
            return Vec::new();
        };
        let Some(dict) = state.dict_for(language) else {
            return Vec::new();
        };
        let mut misspellings = Vec::new();
        for token in tokenize(text) {
            let len = isize::try_from(token.word.len()).unwrap_or(0);
            if len == 0 {
                continue;
            }
            let rc =
                unsafe { (state.api.dict_check)(dict, token.word.as_ptr().cast::<c_char>(), len) };
            if rc > 0 {
                misspellings.push(Misspelling {
                    start: token.utf16_start,
                    length: token.utf16_len,
                });
            }
        }
        misspellings
    }

    fn suggestions(&self, word: &str, language: &str) -> Vec<String> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let Some(state) = guard.as_mut() else {
            return Vec::new();
        };
        let Some(dict) = state.dict_for(language) else {
            return Vec::new();
        };
        let len = isize::try_from(word.len()).unwrap_or(0);
        if len == 0 {
            return Vec::new();
        }
        let mut count: usize = 0;
        let list = unsafe {
            (state.api.dict_suggest)(
                dict,
                word.as_ptr().cast::<c_char>(),
                len,
                std::ptr::addr_of_mut!(count),
            )
        };
        if list.is_null() || count == 0 {
            return Vec::new();
        }
        let mut results = Vec::with_capacity(count);
        for i in 0..count {
            let ptr = unsafe { *list.add(i) };
            if !ptr.is_null() {
                if let Ok(s) = unsafe { CStr::from_ptr(ptr) }.to_str() {
                    results.push(s.to_string());
                }
            }
        }
        unsafe {
            (state.api.dict_free_string_list)(dict, list);
        }
        results
    }

    fn learn(&self, word: &str, language: &str) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };
        let Some(dict) = state.dict_for(language) else {
            return;
        };
        if let Ok(len) = isize::try_from(word.len()) {
            if len > 0 {
                unsafe {
                    (state.api.dict_add)(dict, word.as_ptr().cast::<c_char>(), len);
                }
            }
        }
    }

    fn ignore(&self, word: &str, language: &str) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let Some(state) = guard.as_mut() else {
            return;
        };
        let Some(dict) = state.dict_for(language) else {
            return;
        };
        if let Ok(len) = isize::try_from(word.len()) {
            if len > 0 {
                unsafe {
                    (state.api.dict_add_to_session)(dict, word.as_ptr().cast::<c_char>(), len);
                }
            }
        }
    }

    fn languages(&self) -> Vec<String> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        guard
            .as_ref()
            .map_or_else(Vec::new, |state| state.available_languages.clone())
    }

    fn status(&self) -> SpellCheckStatus {
        if let Some(failure) = &self.failure {
            return failure.clone();
        }
        let Ok(guard) = self.state.lock() else {
            return SpellCheckStatus::BackendMissing;
        };
        guard
            .as_ref()
            .map_or(SpellCheckStatus::BackendMissing, |state| {
                SpellCheckStatus::Ready {
                    language: state.default_language.clone(),
                    languages: state.available_languages.clone(),
                }
            })
    }
}
