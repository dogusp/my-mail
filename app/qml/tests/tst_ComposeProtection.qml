import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Writing encrypted mail (DESIGN §3.40): the switch, its menu, the bar under the tools and the notice above a quote, driven through the
// stand-in core object (ARCHITECTURE §9.13).
TestCase {
    id: testCase

    name: "ComposeProtection"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    readonly property var missing: ({
        icon: "warning", tone: "warning", text: "my-mail has no key for Paul Novak, so Paul couldn't read this.",
        actions: [{ action: "find", text: "Find a key…" }, { action: "readable", text: "Send without encryption" }]
    })

    Component {
        id: partsComponent

        ComposeParts {
            draft: Core.Draft {}
            to: Core.Recipients { field: "to" }
            cc: Core.Recipients { field: "cc" }
            bcc: Core.Recipients { field: "bcc" }
            suggestions: Core.Suggestions {}
            chipPeople: Core.ChipPeople {}
            files: Core.DraftFiles {}
            protection: Core.DraftProtection { can: true }
        }
    }

    Component {
        id: viewComponent

        ComposeView {
            parts: null
        }
    }

    function make(changes: var): ComposeView {
        const parts = partsComponent.createObject(null) as ComposeParts
        parts.to.fill(["Paul Novak <paul.novak@example.com>"])
        const view = createTemporaryObject(viewComponent, testCase, Object.assign({ parts: parts, width: 1000, height: 716 }, changes ?? {}))
        verify(view)
        view.focusStart()
        wait(0)
        return view
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function focusName(): string {
        return testCase.Window.window.activeFocusItem?.objectName ?? ""
    }

    // The second press of a quick pair, with either key, does nothing on a button that was just given the keyboard; afterwards a press counts.
    function pressTooSoon(button: var) {
        verify(button.activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        rest(button)
    }
    function rest(button: var) {
        wait(button.hold.gap + 20)
    }

    function init() {
        testCase.Window.window.requestActivate()
        tryVerify(() => testCase.Window.window.active)
    }

    function cleanup() {
        Session.dark = false
    }

    function test_the_switch_is_only_there_with_a_key() {
        const view = make()
        verify(part(view, "encrypt").visible)
        view.parts.protection.can = false
        verify(!part(view, "encrypt").visible)
        keyClick(Qt.Key_Y, Qt.ControlModifier | Qt.ShiftModifier)
        compare(view.parts.protection.calls, [])
        verify(!part(view, "protectionBar").visible)
        compare(part(view, "protectionBar").height, 0)
    }

    function test_the_switch_and_its_key() {
        const view = make()
        const button = part(view, "encryptButton")
        verify(!button.Accessible.checked)
        mouseClick(button)
        compare(view.parts.protection.mode, "encrypted")
        verify(button.on && button.Accessible.checked)
        compare(part(view, "encrypt").on, true)
        keyClick(Qt.Key_Y, Qt.ControlModifier | Qt.ShiftModifier)
        compare(view.parts.protection.calls, ["setMode encrypted", "setMode none"])
        view.parts.protection.mode = "signed"
        compare(button.text, "Sign only")
        verify(button.on)
    }

    // "Sign every message": the switch is for encrypting, and going back from that is not going unsigned.
    function test_the_switch_of_somebody_who_signs_everything() {
        const view = make()
        const model = view.parts.protection
        const button = part(view, "encryptButton")
        model.signs = true
        model.mode = "signed"
        compare(button.text, "Encrypt")
        verify(!button.on && !button.Accessible.checked)
        verify(part(part(view, "encryptMenu"), "signOnly").marked, "the menu says how it goes")
        mouseClick(button)
        verify(button.on)
        mouseClick(button)
        verify(!button.on)
        part(part(view, "encryptMenu"), "encryptNeither").triggered()
        mouseClick(button)
        compare(model.calls, ["setMode encrypted", "setMode signed", "setMode none", "setMode encrypted"])
    }

    function test_the_menu_with_the_keyboard() {
        const view = make()
        const model = view.parts.protection
        model.mode = "encrypted"
        model.canAlways = true
        part(view, "encryptButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down, Qt.AltModifier)
        const menu = part(view, "encryptMenu")
        tryVerify(() => menu.opened)
        verify(part(menu, "encryptAndSign").marked)
        tryVerify(() => part(menu, "encryptAndSign").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !menu.visible)
        compare(model.mode, "signed")
        tryCompare(testCase.Window.window.activeFocusItem, "objectName", "encryptButton")
        part(menu, "alwaysEncrypt").triggered()
        part(menu, "encryptNeither").triggered()
        part(menu, "encryptSettings").triggered()
        compare(model.calls, ["setMode signed", "setAlways true", "setMode none", "act settings"])
    }

    function test_what_it_does_is_explained() {
        const view = make()
        part(part(view, "encryptMenu"), "encryptExplained").triggered()
        const help = part(view, "encryptHelp")
        tryVerify(() => help.opened)
        tryVerify(() => part(help.contentItem, "encryptHelpClose").activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !help.visible)
    }

    function test_send_stops_at_the_bar() {
        const view = make()
        const model = view.parts.protection
        // It may stop a moment before the words are here.
        model.barWanted()
        wait(0)
        model.bar = model.say(testCase.missing)
        const bar = part(view, "protectionBar")
        verify(bar.visible && bar.height >= Theme.controlXl)
        tryCompare(testCase, "focused", "noticeAction")
        rest(part(bar, "noticeAction"))
        keyClick(Qt.Key_Return)
        tryVerify(() => model.calls.includes("act find"))
        keyClick(Qt.Key_Tab)
        compare(focusName(), "noticeOther")
        keyClick(Qt.Key_Return)
        tryVerify(() => model.calls.includes("act readable"))
        // Settled: the keyboard goes to Send.
        model.bar = model.say({})
        tryCompare(testCase, "focused", "sendButton")
    }
    readonly property string focused: Window.window?.activeFocusItem?.objectName ?? ""

    function test_the_words_take_the_keyboard_only_when_send_stopped() {
        const view = make()
        view.parts.protection.bar = view.parts.protection.say(testCase.missing)
        wait(50)
        compare(focusName(), "bodyArea")
    }

    // The keyring was unlocked from the bar: its buttons go and the bar stays. The keyboard goes on to Send, not to a button nobody sees.
    function test_what_was_settled_in_a_bar_that_stays_leads_to_send() {
        const view = make()
        const model = view.parts.protection
        model.bar = model.say({ icon: "warning", tone: "warning", text: "To encrypt, my-mail needs your system's keyring, and it is locked.",
                                actions: [{ action: "unlock-keyring", text: "Unlock…" }, { action: "readable", text: "Send without encryption" }] })
        const bar = part(view, "protectionBar")
        part(bar, "noticeAction").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(model, "calls", ["act unlock-keyring"])
        model.bar = model.say({ icon: "lock", text: "Only Paul and you can read the text and files." })
        verify(bar.visible)
        tryCompare(testCase, "focused", "sendButton")
    }

    // A double Enter on a button of the bar sends nothing, whether the bar stays or goes; nor does one on Send answer the bar.
    function test_a_quick_second_press_neither_sends_nor_answers_data() {
        return [
            { tag: "Encrypt, the bar stays", action: "encrypt", text: "Encrypt", button: "noticeAction",
              after: { icon: "lock", text: "Only Paul and you can read the text and files." } },
            { tag: "Unlock, the bar stays", action: "unlock-keyring", text: "Unlock…", button: "noticeAction",
              after: { icon: "lock", text: "Only Paul and you can read the text and files." } },
            { tag: "without encryption, the bar goes", action: "find", text: "Find a key…", button: "noticeOther", after: {} }
        ]
    }
    function test_a_quick_second_press_neither_sends_nor_answers(data: var) {
        const view = make()
        const model = view.parts.protection
        model.bar = model.say({ icon: "warning", tone: "warning", text: "Something has to be decided.",
                                actions: [{ action: data.action, text: data.text }, { action: "readable", text: "Send without encryption" }] })
        const bar = part(view, "protectionBar")
        model.barWanted()
        tryCompare(testCase, "focused", "noticeAction")
        pressTooSoon(part(bar, "noticeAction"))
        compare(model.calls, [], "Send was pressed twice, and nobody has read the bar")

        const button = part(bar, data.button)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => model.calls.length === 1)
        model.bar = model.say(data.after)
        compare(bar.visible, data.after.text !== undefined)
        tryCompare(testCase, "focused", "sendButton")
        const send = part(view, "sendButton")
        pressTooSoon(send)
        verify(!view.draft.calls.includes("send"))
        keyClick(Qt.Key_Return)
        tryVerify(() => view.draft.calls.includes("send"))
    }

    // Other words with a button in the same place take the keyboard from nobody.
    function test_other_words_leave_the_keyboard_where_it_is() {
        const view = make()
        const model = view.parts.protection
        model.bar = model.say(testCase.missing)
        const bar = part(view, "protectionBar")
        part(bar, "noticeAction").forceActiveFocus(Qt.TabFocusReason)
        model.bar = model.say(Object.assign({}, testCase.missing, { text: "my-mail has no key for Paul and Lena, so they couldn't read this." }))
        wait(50)
        compare(focusName(), "noticeAction")
    }

    function test_it_is_offered_once() {
        const view = make()
        const model = view.parts.protection
        model.bar = model.say({ icon: "lock", text: "Paul can read encrypted mail.", dismiss: "Don't encrypt this message",
                                actions: [{ action: "encrypt", text: "Encrypt" }] })
        const bar = part(view, "protectionBar")
        waitForRendering(view)
        compare(part(bar, "noticeDismiss").text, "Don't encrypt this message")
        mouseClick(part(bar, "noticeDismiss"))
        mouseClick(part(bar, "noticeAction"))
        compare(model.calls, ["act dont-offer", "act encrypt"])
    }

    function test_our_own_key_is_unlocked_in_the_bar() {
        const view = make()
        const model = view.parts.protection
        const ask = changes => model.say(Object.assign({ icon: "warning", tone: "warning", text: "To encrypt, unlock your key.", asks: true,
                                                         actions: [{ action: "readable", text: "Send without encryption" }] }, changes))
        model.bar = ask({})
        model.barWanted()
        const bar = part(view, "protectionBar")
        const field = part(bar, "messagePassphrase")
        tryVerify(() => field.input.activeFocus)
        for (const letter of "abc")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        compare(model.calls, ["unlock 3 false"])
        // Used, it is gone from the field.
        model.bar = ask({ busy: true, piece: "1" })
        compare(field.text, "")
        model.bar = ask({ piece: "1", problem: "That isn't the passphrase of this key." })
        compare(field.problem, "That isn't the passphrase of this key.")
        tryVerify(() => field.input.activeFocus)
        model.bar = model.say({})
        verify(!bar.visible)
    }

    function test_too_large_leads_to_the_files() {
        const view = make()
        view.parts.files.fill()
        view.parts.protection.act("files")
        tryVerify(() => part(view, "attachmentTray").activeFocus || focusName().length > 0)
        let item = testCase.Window.window.activeFocusItem
        while (item && item !== part(view, "attachmentTray"))
            item = item.parent
        verify(item)
    }

    function test_the_notice_above_the_quote() {
        const view = make()
        const model = view.parts.protection
        view.parts.draft.hasQuote = true
        model.quote = model.say({ icon: "warning", tone: "warning", title: "Is this from Paul?", text: "Nobody signed this message.",
                                  actions: [{ action: "remove-quote", text: "Leave out the quote" }, { action: "keep-quote", text: "Keep it" }] })
        const notice = part(view, "quoteProtection")
        verify(notice.visible)
        waitForRendering(view)
        verify(notice.y < part(view, "quoteFold").y)
        part(notice, "protection-keep-quote").click()
        compare(model.calls, ["act keep-quote"])
        // One that says why there is no quote.
        view.parts.draft.hasQuote = false
        model.quote = model.say({ icon: "info", text: "The encrypted text was left out of your answer." })
        verify(notice.visible)
        model.quote = model.say({})
        verify(!notice.visible)
    }

    function test_the_chips_say_who_can_read_it() {
        const view = make()
        const chip = part(view, "toChip0")
        verify(!part(chip, "chipSign").visible)
        view.parts.to.setProperty(0, "readable", "warning")
        verify(part(chip, "chipSign").visible)
        compare(part(chip, "chipSign").glyph, "warning")
        view.parts.to.setProperty(0, "readable", "lock")
        compare(part(chip, "chipSign").glyph, "lock")
    }

    function test_it_fits_a_narrow_window_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_it_fits_a_narrow_window(data: var) {
        Session.dark = data.dark
        const view = make({ width: 500, height: 600 })
        const model = view.parts.protection
        model.mode = "encrypted"
        model.bar = model.say(testCase.missing)
        const bar = part(view, "protectionBar")
        const action = part(bar, "noticeAction")
        const other = part(bar, "noticeOther")
        waitForRendering(view)
        verify(other.mapToItem(view, other.width, 0).x <= view.width)
        verify(action.mapToItem(view, 0, 0).x >= 0)
        const save = part(view, "discardButton")
        const encrypt = part(view, "encrypt")
        verify(encrypt.mapToItem(view, encrypt.width, 0).x <= save.mapToItem(view, 0, 0).x)
        compare(part(view, "fromRow").mapToItem(view, 0, 0).y, bar.mapToItem(view, 0, bar.height).y)
    }
}
