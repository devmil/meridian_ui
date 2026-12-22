pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Templates as T
import QtTest
import Meridian

Item {
    id: host
    width: 500
    height: 400

    QtObject {
        id: fakeChecker
        property bool available: true
        property int revision: 0
        property var dictionary: ({
            "helo": ["hello", "help", "halo"],
            "wrld": ["world", "wild"],
            "grüße": ["Grüße"],
            "feler": ["Fehler", "Felder"],
            "tpyo": ["typo", "type"]
        })
        property var learned: ([])
        property var ignored: ([])
        property int checkCalls: 0

        function reset() {
            available = true
            revision = 0
            learned = []
            ignored = []
            checkCalls = 0
        }

        function check(text, language) {
            checkCalls += 1
            const results = []
            const regex = /[A-Za-z\u00C0-\u024F]+/g
            let match
            while ((match = regex.exec(text)) !== null) {
                const word = match[0]
                const lower = word.toLowerCase()
                if (learned.indexOf(lower) >= 0 || ignored.indexOf(lower) >= 0)
                    continue
                if (dictionary[lower] !== undefined) {
                    results.push({ start: match.index, length: word.length })
                }
            }
            return results
        }

        function suggestions(word, language) {
            return dictionary[String(word).toLowerCase()] ?? []
        }

        function learn(word, language) {
            const lower = String(word).toLowerCase()
            if (learned.indexOf(lower) < 0)
                learned = learned.concat([lower])
            revision += 1
        }

        function ignore(word, language) {
            const lower = String(word).toLowerCase()
            if (ignored.indexOf(lower) < 0)
                ignored = ignored.concat([lower])
            revision += 1
        }
    }

    QtObject {
        id: jsonChecker
        property bool available: true
        function check(text, language) {
            const idx = text.indexOf("tpyo")
            if (idx < 0)
                return "[]"
            return JSON.stringify([{ start: idx, length: 4 }])
        }
        function suggestions(word, language) {
            return JSON.stringify(["typo", "type"])
        }
        function learn(word, language) {}
        function ignore(word, language) {}
    }

    Component {
        id: fieldComponent
        MeridianTextField {
            width: 300
        }
    }

    Component {
        id: areaComponent
        MeridianTextArea {
            width: 300
        }
    }

    Component {
        id: richTextComponent
        T.TextArea {
            width: 320
            height: 160
            textFormat: TextEdit.RichText
            wrapMode: TextEdit.Wrap
            property alias spell: richSpell
            MeridianSpellCheck {
                id: richSpell
                target: parent
                debounceMs: 20
            }
        }
    }

    TestCase {
        id: testCase
        name: "SpellCheck"
        when: windowShown

        function init() {
            fakeChecker.reset()
            Theme.spellChecker = null
            Theme.spellCheckLanguage = ""
        }

        function cleanup() {
            Theme.spellChecker = null
            Theme.spellCheckLanguage = ""
        }

        function textMenuOf(item) {
            for (let i = 0; i < item.children.length; i += 1) {
                if (item.children[i].actions !== undefined && item.children[i].openAtCursor !== undefined)
                    return item.children[i]
            }
            return null
        }

        function test_inactive_without_checker_or_when_unavailable() {
            const field = createTemporaryObject(fieldComponent, host, { text: "helo wrld" })
            verify(!field.spellCheckHelper.active)
            compare(field.spellCheckHelper.misspellings.length, 0)

            fakeChecker.available = false
            field.spellChecker = fakeChecker
            verify(!field.spellCheckHelper.active)
            compare(field.spellCheckHelper.misspellings.length, 0)
        }

        function test_disabled_for_password_readonly_search_plain_and_monospace() {
            Theme.spellChecker = fakeChecker

            const search = createTemporaryObject(fieldComponent, host, {
                variant: MeridianTextField.Search,
                text: "helo"
            })
            verify(!search.spellCheck)
            verify(!search.spellCheckHelper.active)

            const plain = createTemporaryObject(fieldComponent, host, {
                variant: MeridianTextField.Plain,
                text: "helo"
            })
            verify(!plain.spellCheck)
            verify(!plain.spellCheckHelper.active)

            const mono = createTemporaryObject(fieldComponent, host, {
                monospace: true,
                text: "helo"
            })
            verify(!mono.spellCheck)
            verify(!mono.spellCheckHelper.active)

            const pwd = createTemporaryObject(fieldComponent, host, {
                echoMode: TextInput.Password,
                text: "helo"
            })
            verify(!pwd.spellCheckHelper.active)

            const ro = createTemporaryObject(fieldComponent, host, {
                readOnly: true,
                text: "helo"
            })
            verify(!ro.spellCheckHelper.active)

            const monoArea = createTemporaryObject(areaComponent, host, {
                monospace: true,
                text: "helo"
            })
            verify(!monoArea.spellCheck)
            verify(!monoArea.spellCheckHelper.active)
        }

        function test_detects_misspellings_including_unicode_and_emojis() {
            Theme.spellChecker = fakeChecker
            // 😀 is a UTF-16 surrogate pair (length 2).
            const field = createTemporaryObject(fieldComponent, host, {
                text: "😀 helo feler"
            })
            verify(field.spellCheckHelper.active)
            compare(field.spellCheckHelper.misspellings.length, 2)
            compare(field.spellCheckHelper.misspellings[0].word, "helo")
            compare(field.spellCheckHelper.misspellings[0].start, 3)
            compare(field.spellCheckHelper.misspellings[1].word, "feler")
            compare(field.spellCheckHelper.misspellings[1].start, 8)
            verify(field.spellCheckHelper.visible)
        }

        function test_accepts_json_string_checker_contract() {
            const field = createTemporaryObject(fieldComponent, host, {
                spellChecker: jsonChecker,
                text: "a tpyo here"
            })
            verify(field.spellCheckHelper.active)
            compare(field.spellCheckHelper.misspellings.length, 1)
            compare(field.spellCheckHelper.misspellings[0].word, "tpyo")
            compare(field.spellCheckHelper.suggestionsFor("tpyo"), ["typo", "type"])
        }

        function test_suppresses_word_currently_being_typed_until_cursor_leaves() {
            Theme.spellChecker = fakeChecker
            const field = createTemporaryObject(fieldComponent, host)
            field.spellCheckHelper.debounceMs = 20
            field.forceActiveFocus()
            field.text = "helo"
            field.cursorPosition = 4
            tryCompare(fakeChecker, "checkCalls", 1)
            // Cursor is still on "helo" while typing: suppressed.
            compare(field.spellCheckHelper.misspellings.length, 0)

            // Move cursor away (e.g. jump to start after space).
            field.text = "helo world"
            field.cursorPosition = 10
            tryCompare(field.spellCheckHelper, "hasMisspellings", true)
            compare(field.spellCheckHelper.misspellings[0].word, "helo")
        }

        function test_text_menu_offers_suggestions_learn_and_ignore() {
            Theme.spellChecker = fakeChecker
            const field = createTemporaryObject(fieldComponent, host, {
                text: "helo wrld"
            })
            const menu = textMenuOf(field)
            verify(menu !== null)
            field.forceActiveFocus()
            field.cursorPosition = 2 // inside "helo"
            menu.openAtCursor()
            verify(menu.menu !== null)
            tryCompare(menu, "opened", true)

            // Collect item texts from the built menu.
            const labels = []
            for (let i = 0; i < menu.menu.count; i += 1) {
                const item = menu.menu.itemAt(i)
                if (item && item.text !== undefined && item.text.length > 0)
                    labels.push(item.text)
            }
            verify(labels.indexOf("hello") >= 0, "offers first suggestion")
            verify(labels.indexOf("Add to Dictionary") >= 0, "offers Add to Dictionary")
            verify(labels.indexOf("Ignore") >= 0, "offers Ignore")

            // Trigger the first suggestion ("hello").
            menu.menu.itemAt(0).triggered()
            menu.menu.close()
            compare(field.text, "hello wrld")
            compare(field.spellCheckHelper.misspellings.length, 1)
            compare(field.spellCheckHelper.misspellings[0].word, "wrld")
        }

        function test_learn_and_ignore_broadcast_via_revision() {
            Theme.spellChecker = fakeChecker
            const fieldA = createTemporaryObject(fieldComponent, host, { text: "helo wrld" })
            const fieldB = createTemporaryObject(fieldComponent, host, { text: "helo wrld" })
            compare(fieldA.spellCheckHelper.misspellings.length, 2)
            compare(fieldB.spellCheckHelper.misspellings.length, 2)

            fieldA.spellCheckHelper.learn("helo")
            compare(fieldA.spellCheckHelper.misspellings.length, 1)
            compare(fieldB.spellCheckHelper.misspellings.length, 1)
            compare(fieldB.spellCheckHelper.misspellings[0].word, "wrld")

            fieldA.spellCheckHelper.ignore("wrld")
            compare(fieldA.spellCheckHelper.misspellings.length, 0)
            compare(fieldB.spellCheckHelper.misspellings.length, 0)
        }

        function test_rich_text_detects_and_replaces_preserving_formatting() {
            Theme.spellChecker = fakeChecker
            const editor = createTemporaryObject(richTextComponent, host, {
                text: "<p>Say <b>helo</b> to the <i>wrld</i></p>"
            })
            verify(editor.spell.active)
            compare(editor.spell.misspellings.length, 2)
            compare(editor.spell.misspellings[0].word, "helo")
            compare(editor.spell.misspellings[1].word, "wrld")

            const ok = editor.spell.replaceMisspelling(editor.spell.misspellings[0], "hello")
            verify(ok)
            compare(editor.getText(0, editor.length), "Say hello to the wrld")
            // Bold formatting around "hello" is preserved in the rich-text HTML.
            verify(editor.text.indexOf("font-weight:700") >= 0 || editor.text.indexOf("<b>") >= 0,
                   "rich text bold formatting preserved: " + editor.text)
            compare(editor.spell.misspellings.length, 1)
            compare(editor.spell.misspellings[0].word, "wrld")
        }

        function test_underline_canvas_mounts_only_with_misspellings() {
            Theme.spellChecker = fakeChecker
            const field = createTemporaryObject(fieldComponent, host, { text: "hello world" })
            const loader = findChild(field.spellCheckHelper, "meridian-spellcheck-underline-loader")
            verify(loader !== null)
            compare(loader.active, false)
            compare(findChild(field.spellCheckHelper, "meridian-spellcheck-underline-canvas"), null)

            field.text = "helo world"
            field.spellCheckHelper.recheckNow()
            compare(loader.active, true)
            verify(findChild(field.spellCheckHelper, "meridian-spellcheck-underline-canvas") !== null)

            field.text = "hello world"
            field.spellCheckHelper.recheckNow()
            compare(loader.active, false)
            compare(loader.item, null)
            tryVerify(() => findChild(field.spellCheckHelper, "meridian-spellcheck-underline-canvas") === null, 500)
        }
    }
}
