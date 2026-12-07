# meridian_spellcheck

Optional native spell-check companion crate for `meridian_ui` QML (and Flutter
desktop) applications.

## Backends

| Platform | Backend | Runtime dependency |
|---|---|---|
| Linux | `libenchant-2` loaded at runtime via `dlopen` | Optional (`libenchant-2.so.2` + dictionaries); degrades cleanly when absent |
| macOS | `NSSpellChecker` (`AppKit` / `Foundation`) | Built into macOS |
| Windows | `ISpellCheckerFactory` / `ISpellChecker` (COM) | Built into Windows 8+ |

## Contract with `MeridianSpellCheck` (QML)

Expose a `QObject` (e.g. via `qtbridge`) and assign it to `Theme.spellChecker`:

- `available: bool` — `checker.is_available()`
- `revision: int` — incremented on `learn()` / `ignore()` so open fields recheck
- `check(text, language) -> String` — `checker.check_json(&text, &language)` (UTF-16 ranges)
- `suggestions(word, language) -> Vec<String>` — `checker.suggestions(&word, &language)`
- `learn(word, language)` — `checker.learn(&word, &language)`
- `ignore(word, language)` — `checker.ignore(&word, &language)`

## Setup status

`status()` returns a `SpellCheckStatus` for settings pages and setup help:

- `Ready { language, languages }`: checking works; `language` is the dictionary
  an empty language tag selects (Linux: from `LC_ALL`, `LC_MESSAGES` or `LANG`,
  falling back to `en_US`, `en`, then the first installed one).
- `BackendMissing`: the spell-check library could not be loaded (Linux:
  `libenchant-2.so.2`).
- `NoDictionaries`: Enchant loaded but has no dictionaries (Linux: install a
  Hunspell or Aspell dictionary for the language).

The status is read once, when the checker is created; create a new
`PlatformSpellChecker` to probe again after the user installs packages.
