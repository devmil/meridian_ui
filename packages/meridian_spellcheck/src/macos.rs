//! macOS spellcheck backend using `NSSpellChecker` from AppKit.
//!
//! Uses the Objective-C runtime directly (`objc_getClass`, `sel_registerName`,
//! `objc_msgSend`) with typed function-pointer casts (ABI-safe on both Apple
//! Silicon and x86_64) and an autorelease pool per call.

use std::ffi::{c_char, c_void, CStr};
use std::sync::Mutex;

use crate::tokenizer::tokenize;
use crate::{Misspelling, SpellChecker};

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NSRange {
    location: usize,
    length: usize,
}

const NS_NOT_FOUND: usize = usize::MAX;
const NS_UTF8_STRING_ENCODING: usize = 4;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

struct AutoreleasePool(*mut c_void);

impl AutoreleasePool {
    fn new() -> Self {
        Self(unsafe { objc_autoreleasePoolPush() })
    }
}

impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

unsafe fn sel(name: &[u8]) -> *mut c_void {
    sel_registerName(name.as_ptr().cast::<c_char>())
}

unsafe fn nsstring_from_str(s: &str) -> *mut c_void {
    let cls = objc_getClass(b"NSString\0".as_ptr().cast::<c_char>());
    let alloc: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const c_void);
    let init: extern "C" fn(*mut c_void, *mut c_void, *const c_void, usize, usize) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const c_void);
    let autorelease: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const c_void);

    let obj = alloc(cls, sel(b"alloc\0"));
    if obj.is_null() {
        return std::ptr::null_mut();
    }
    let initialized = init(
        obj,
        sel(b"initWithBytes:length:encoding:\0"),
        s.as_ptr().cast::<c_void>(),
        s.len(),
        NS_UTF8_STRING_ENCODING,
    );
    if initialized.is_null() {
        return std::ptr::null_mut();
    }
    autorelease(initialized, sel(b"autorelease\0"))
}

unsafe fn nsstring_to_string(obj: *mut c_void) -> Option<String> {
    if obj.is_null() {
        return None;
    }
    let utf8: extern "C" fn(*mut c_void, *mut c_void) -> *const c_char =
        std::mem::transmute(objc_msgSend as *const c_void);
    let ptr = utf8(obj, sel(b"UTF8String\0"));
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok().map(ToOwned::to_owned)
}

unsafe fn shared_spell_checker() -> *mut c_void {
    let cls = objc_getClass(b"NSSpellChecker\0".as_ptr().cast::<c_char>());
    if cls.is_null() {
        return std::ptr::null_mut();
    }
    let get_shared: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        std::mem::transmute(objc_msgSend as *const c_void);
    get_shared(cls, sel(b"sharedSpellChecker\0"))
}

pub struct MacosSpellChecker {
    lock: Mutex<()>,
    document_tag: isize,
}

impl MacosSpellChecker {
    pub fn new() -> Self {
        let _pool = AutoreleasePool::new();
        let tag = unsafe {
            let cls = objc_getClass(b"NSSpellChecker\0".as_ptr().cast::<c_char>());
            if cls.is_null() {
                0
            } else {
                let unique_tag: extern "C" fn(*mut c_void, *mut c_void) -> isize =
                    std::mem::transmute(objc_msgSend as *const c_void);
                unique_tag(cls, sel(b"uniqueSpellDocumentTag\0"))
            }
        };
        Self {
            lock: Mutex::new(()),
            document_tag: tag,
        }
    }
}

impl SpellChecker for MacosSpellChecker {
    fn is_available(&self) -> bool {
        let _pool = AutoreleasePool::new();
        unsafe { !shared_spell_checker().is_null() }
    }

    fn check(&self, text: &str, language: &str) -> Vec<Misspelling> {
        let Ok(_guard) = self.lock.lock() else {
            return Vec::new();
        };
        let _pool = AutoreleasePool::new();
        let checker = unsafe { shared_spell_checker() };
        if checker.is_null() {
            return Vec::new();
        }
        let check_fn: extern "C" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            isize,
            *mut c_void,
            bool,
            isize,
            *mut isize,
        ) -> NSRange = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let check_sel = unsafe {
            sel(b"checkSpellingOfString:startingAt:language:wrap:inSpellDocumentWithTag:wordCount:\0")
        };
        let ns_lang = if language.is_empty() {
            std::ptr::null_mut()
        } else {
            unsafe { nsstring_from_str(language) }
        };

        let mut misspellings = Vec::new();
        for token in tokenize(text) {
            let ns_word = unsafe { nsstring_from_str(token.word) };
            if ns_word.is_null() {
                continue;
            }
            let range = check_fn(
                checker,
                check_sel,
                ns_word,
                0,
                ns_lang,
                false,
                self.document_tag,
                std::ptr::null_mut(),
            );
            if range.location != NS_NOT_FOUND && range.length > 0 {
                misspellings.push(Misspelling {
                    start: token.utf16_start,
                    length: token.utf16_len,
                });
            }
        }
        misspellings
    }

    fn suggestions(&self, word: &str, language: &str) -> Vec<String> {
        let Ok(_guard) = self.lock.lock() else {
            return Vec::new();
        };
        let _pool = AutoreleasePool::new();
        let checker = unsafe { shared_spell_checker() };
        if checker.is_null() {
            return Vec::new();
        }
        let ns_word = unsafe { nsstring_from_str(word) };
        if ns_word.is_null() {
            return Vec::new();
        }
        let ns_lang = if language.is_empty() {
            std::ptr::null_mut()
        } else {
            unsafe { nsstring_from_str(language) }
        };
        let utf16_len = word.encode_utf16().count();
        let range = NSRange {
            location: 0,
            length: utf16_len,
        };
        let guesses_fn: extern "C" fn(
            *mut c_void,
            *mut c_void,
            NSRange,
            *mut c_void,
            *mut c_void,
            isize,
        ) -> *mut c_void = unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let array = guesses_fn(
            checker,
            unsafe { sel(b"guessesForWordRange:inString:language:inSpellDocumentWithTag:\0") },
            range,
            ns_word,
            ns_lang,
            self.document_tag,
        );
        if array.is_null() {
            return Vec::new();
        }
        let count_fn: extern "C" fn(*mut c_void, *mut c_void) -> usize =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let object_at_fn: extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let count = count_fn(array, unsafe { sel(b"count\0") });
        let at_sel = unsafe { sel(b"objectAtIndex:\0") };
        let mut results = Vec::with_capacity(count);
        for i in 0..count {
            let item = object_at_fn(array, at_sel, i);
            if let Some(s) = unsafe { nsstring_to_string(item) } {
                results.push(s);
            }
        }
        results
    }

    fn learn(&self, word: &str, _language: &str) {
        let Ok(_guard) = self.lock.lock() else {
            return;
        };
        let _pool = AutoreleasePool::new();
        let checker = unsafe { shared_spell_checker() };
        if checker.is_null() {
            return;
        }
        let ns_word = unsafe { nsstring_from_str(word) };
        if ns_word.is_null() {
            return;
        }
        let learn_fn: extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        learn_fn(checker, unsafe { sel(b"learnWord:\0") }, ns_word);
    }

    fn ignore(&self, word: &str, _language: &str) {
        let Ok(_guard) = self.lock.lock() else {
            return;
        };
        let _pool = AutoreleasePool::new();
        let checker = unsafe { shared_spell_checker() };
        if checker.is_null() {
            return;
        }
        let ns_word = unsafe { nsstring_from_str(word) };
        if ns_word.is_null() {
            return;
        }
        let ignore_fn: extern "C" fn(*mut c_void, *mut c_void, *mut c_void, isize) =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        ignore_fn(
            checker,
            unsafe { sel(b"ignoreWord:inSpellDocumentWithTag:\0") },
            ns_word,
            self.document_tag,
        );
    }

    fn languages(&self) -> Vec<String> {
        let Ok(_guard) = self.lock.lock() else {
            return Vec::new();
        };
        let _pool = AutoreleasePool::new();
        let checker = unsafe { shared_spell_checker() };
        if checker.is_null() {
            return Vec::new();
        }
        let langs_fn: extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let array = langs_fn(checker, unsafe { sel(b"availableLanguages\0") });
        if array.is_null() {
            return Vec::new();
        }
        let count_fn: extern "C" fn(*mut c_void, *mut c_void) -> usize =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let object_at_fn: extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void =
            unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
        let count = count_fn(array, unsafe { sel(b"count\0") });
        let at_sel = unsafe { sel(b"objectAtIndex:\0") };
        let mut results = Vec::with_capacity(count);
        for i in 0..count {
            let item = object_at_fn(array, at_sel, i);
            if let Some(s) = unsafe { nsstring_to_string(item) } {
                results.push(s);
            }
        }
        results
    }
}
