import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The bars over the list, links to addresses, the first days' keys, recovery and long conversations
// (DESIGN §3.23 – §3.25), driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "Notices"
    width: 900
    height: 700
    visible: true
    when: windowShown

    Component {
        id: harness

        Rectangle {
            property alias notices: notices
            property alias notes: notes
            property alias bars: bars
            property alias dialog: dialog
            property alias keychain: keychain
            property alias waiting: waiting
            property alias card: card
            property alias recovery: recovery
            property alias helpSpy: helpSpy
            property alias pageSpy: pageSpy
            property alias keysSpy: keysSpy

            width: testCase.width
            height: testCase.height
            color: Theme.window

            Core.Notices { id: notices }
            Core.DraftNotes { id: notes }

            ListNotices {
                id: bars

                width: 360
                notices: notices
            }
            MailLinkWaiting {
                id: waiting

                y: 200
                width: 360
                text: notices.waitingText
            }
            ReadingFirstDays {
                id: card

                x: 400
                visible: notices.teachKeys
                notices: notices
            }
            ComposeRecovery {
                id: recovery

                y: 350
                width: 700
                notes: notes
            }
            MailLinkDialog {
                id: dialog

                notices: notices
            }
            KeychainDialog {
                id: keychain

                notices: notices
            }
            SignalSpy { id: helpSpy; target: bars; signalName: "mailLinkHelpRequested" }
            SignalSpy { id: pageSpy; target: notices; signalName: "repliesPageRequested" }
            SignalSpy { id: keysSpy; target: card; signalName: "shortcutsRequested" }
        }
    }

    function make(): var {
        const h = createTemporaryObject(harness, testCase)
        h.forceActiveFocus()
        return h
    }

    function cleanup() {
        Session.reset()
    }

    function find(item: var, name: string): var {
        const found = findChild(item, name)
        verify(found, name)
        return found
    }

    function press(item: var) {
        verify(waitForPolish(testCase.Window.window))
        mouseClick(item)
    }

    // --- The bars over the list ---------------------------------------------------------------------

    function test_a_backup_can_wait_a_month() {
        const h = make()
        h.notices.keyText = "There is no backup of your key for Club. If this computer breaks, encrypted mail is lost."
        const bar = find(h.bars, "keyBar")
        verify(bar.visible)
        const later = find(bar, "noticeOther")
        compare(later.text, "In a month")
        press(later)
        verify(h.notices.calls.includes("keyLater"))
        verify(!bar.visible)
        // A certificate that ends can't be put off here.
        h.notices.keyCanWait = false
        h.notices.keyText = "Your certificate for Work ends in 30 days."
        verify(bar.visible && !later.visible)
    }

    function test_nothing_to_say_takes_no_room() {
        const h = make()
        verify(!h.bars.visible)
        verify(!h.recovery.visible)
        verify(!h.waiting.visible)
    }

    function test_the_keyring_is_locked() {
        const h = make()
        const bar = find(h.bars, "keyringBar")
        const said = []
        bar.announced.connect(text => said.push(text))
        const words = "Your system's keyring is locked, so my-mail can't sign in. "
            + "What is on this computer can be read; changes are kept."
        h.notices.repliesText = "Automatic replies on until Thu 08:00"
        h.notices.keyringText = words
        verify(bar.visible)
        verify(waitForPolish(testCase.Window.window))
        compare(bar.y, 0, "over everything else")
        tryCompare(said, "length", 1)
        compare(said, [words])
        verify(!bar.actionButton.activeFocus, "it doesn't take the focus")
        compare(bar.iconName, "lock")
        verify(!find(bar, "noticeDismiss").visible, "it stays while it is locked")
        compare(bar.actionButton.text, "Unlock…")
        press(bar.actionButton)
        compare(h.notices.calls, ["actOnKeyring"])
        tryCompare(said, "length", 2)
        verify(said[1].startsWith("Still locked."))
        verify(bar.visible)
        h.notices.keyringText = ""
        verify(!bar.visible && find(h.bars, "repliesBar").visible)
        wait(20)
        compare(said.length, 2, "nothing is said when it goes")
    }

    function test_no_keyring_by_keyboard() {
        const h = make()
        h.notices.keyringText = "No keyring is running on this computer, so my-mail can't sign in. "
            + "Start GNOME Keyring, KWallet or KeePassXC."
        h.notices.keyringAction = "Try again"
        keyClick(Qt.Key_Tab)
        const button = find(find(h.bars, "keyringBar"), "noticeBoxed")
        verify(button.activeFocus)
        compare(button.text, "Try again")
        keyClick(Qt.Key_Space)
        compare(h.notices.calls, ["actOnKeyring"])
    }

    function test_the_reminder() {
        const h = make()
        h.notices.repliesText = "Automatic replies on until Thu 08:00"
        const bar = find(h.bars, "repliesBar")
        verify(bar.visible)
        verify(!find(bar, "noticeDismiss").visible, "it stays while they are on")
        compare(bar.actionButton.Accessible.name, "Turn off the automatic replies")
        press(find(bar, "noticeText"))
        compare(h.notices.calls, ["showReplies"])
        compare(h.pageSpy.count, 1)
        press(bar.actionButton)
        compare(h.notices.calls, ["showReplies", "actOnReplies"])
        verify(!bar.visible)
    }

    function test_the_reminder_by_keyboard() {
        const h = make()
        h.notices.repliesText = "Automatic replies are on in Work and Personal."
        h.notices.repliesAction = "Show"
        keyClick(Qt.Key_Tab)
        const bar = find(h.bars, "repliesBar")
        const link = find(bar, "noticeLink")
        verify(link.activeFocus)
        compare(link.Accessible.role, Accessible.Link)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Tab)
        verify(find(bar, "noticeBoxed").activeFocus)
        keyClick(Qt.Key_Space)
        compare(h.notices.calls, ["showReplies", "actOnReplies"])
        compare(h.pageSpy.count, 2)
    }

    function test_the_question_about_mail_links() {
        const h = make()
        h.notices.askMailLinks = true
        const bar = find(h.bars, "mailLinkBar")
        const dismiss = find(bar, "noticeDismiss")
        compare(dismiss.text, "Don't ask again")
        press(dismiss)
        compare(h.notices.calls, ["answerMailLinks"])
        compare(h.helpSpy.count, 0)
        verify(!h.bars.visible)
        h.notices.askMailLinks = true
        press(bar.actionButton)
        compare(h.helpSpy.count, 1)
        compare(h.notices.calls.length, 2, "shown how, it is not asked again either")
    }

    function test_bars_wrap_in_a_narrow_list() {
        const h = make()
        h.bars.width = 240
        Session.textScale = 1.5
        h.notices.repliesText = "Automatic replies are on in Work and Personal."
        h.notices.askMailLinks = true
        h.notices.keyringText = "Still locked. Unlock the keyring when it suits you; until then no new mail comes."
        for (const name of ["keyringBar", "repliesBar", "mailLinkBar"]) {
            const bar = find(h.bars, name)
            const words = find(bar, "noticeText")
            verify(words.width > 40, name + " keeps room for its words: " + words.width)
            verify(words.height <= bar.height)
            tryVerify(() => bar.actionButton.mapToItem(bar, 0, 0).x + bar.actionButton.width <= bar.width)
        }
    }

    // --- Before macOS asks ----------------------------------------------------------------------------

    function test_the_card_before_macos_asks() {
        const h = make()
        verify(!h.keychain.visible)
        h.notices.warnsOfQuestion = true
        tryVerify(() => h.keychain.opened)
        const page = h.keychain.contentItem
        compare(h.keychain.width, 364)
        verify(find(page, "keychainContinue").activeFocus)
        compare(find(page, "keychainStep").Accessible.name,
                "Type the password you unlock this Mac with, then choose Always Allow.")
        const words = Array.from(find(page, "keychainStep").children).filter(one => one.isChoice !== undefined)
        compare(words.filter(one => one.isChoice).map(one => one.text), ["Always", "Allow."])
        compare(words.length, 12)
        keyClick(Qt.Key_Space)
        tryVerify(() => !h.keychain.visible)
        compare(h.notices.calls, ["actOnKeyring"], "closing it is no second answer")
    }

    function test_not_now_data() {
        return [{ tag: "button" }, { tag: "Esc" }]
    }

    function test_not_now(data) {
        const h = make()
        h.notices.warnsOfQuestion = true
        tryVerify(() => h.keychain.opened)
        if (data.tag === "Esc")
            keyClick(Qt.Key_Escape)
        else
            press(find(h.keychain.contentItem, "keychainNotNow"))
        tryVerify(() => !h.keychain.visible)
        compare(h.notices.calls, ["leaveKeyring"])
        verify(find(h.bars, "keyringBar").visible, "as with a locked keyring")
    }

    // Wanted again while it fades away.
    function test_the_card_that_is_wanted_again_while_it_fades_away() {
        const h = make()
        h.notices.warnsOfQuestion = true
        tryVerify(() => h.keychain.opened)
        h.notices.warnsOfQuestion = false
        tryVerify(() => h.keychain.keeper.leaving)
        h.notices.warnsOfQuestion = true
        // Longer than the fade.
        wait(2 * Theme.fadeNormal + 50)
        verify(h.keychain.opened && !h.keychain.keeper.leaving)
        verify(find(h.keychain.contentItem, "keychainContinue").activeFocus)
        compare(h.notices.calls, [])
    }

    function test_the_card_waits_for_its_window() {
        const h = make()
        h.keychain.canShow = false
        h.notices.warnsOfQuestion = true
        verify(!h.keychain.visible)
        h.keychain.canShow = true
        tryVerify(() => h.keychain.opened)
        // It was opened somewhere else.
        h.notices.warnsOfQuestion = false
        tryVerify(() => !h.keychain.visible)
        compare(h.notices.calls, [])
    }

    function test_the_card_with_large_text() {
        Session.textScale = 2
        const h = make()
        h.notices.warnsOfQuestion = true
        tryVerify(() => h.keychain.opened)
        const step = find(h.keychain.contentItem, "keychainStep")
        for (const word of step.children)
            verify(word.x + word.width <= step.width + 1, word.text)
    }

    // --- Links to addresses ---------------------------------------------------------------------------

    function test_show_me_how() {
        const h = make()
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        verify(find(h.dialog.contentItem, "linkDone").activeFocus)
        const box = find(h.dialog.contentItem, "linkCommand")
        verify(box.text.startsWith("xdg-settings set default-url-scheme-handler mailto"))
        press(box.button)
        press(find(h.dialog.contentItem, "linkTry"))
        compare(h.notices.calls, ["copyLinkCommand", "tryMailLink"])
        verify(h.dialog.opened, "the answer is seen beside it")
        keyClick(Qt.Key_Space)
        tryVerify(() => !h.dialog.visible)
    }

    function test_show_me_how_in_a_small_window() {
        const window = testCase.Window.window
        window.width = 480
        window.height = 400
        Session.textScale = 2
        const h = make()
        h.width = 480
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        const page = h.dialog.contentItem.view
        verify(page.contentHeight > page.height, "it scrolls")
        const done = find(h.dialog.contentItem, "linkDone")
        verify(done.activeFocus && done.mapToItem(null, 0, done.height).y <= 400, "its button stays in sight")
        keyClick(Qt.Key_End)
        compare(page.contentY, page.contentHeight - page.height)
        verify(h.dialog.height <= 400)
        window.width = testCase.width
        window.height = testCase.height
    }

    function test_a_link_waits_for_an_account() {
        const h = make()
        h.notices.waitingText = "Your message to " + "a".repeat(120) + "@example.com opens when an account is added."
        verify(h.waiting.visible)
        const words = find(h.waiting, "waitingText")
        verify(words.lineCount > 1)
        verify(words.contentWidth <= words.width + 1, "a long address breaks")
        compare(words.textFormat, Text.PlainText)
    }

    // --- The first days ----------------------------------------------------------------------------------

    function test_the_first_days() {
        const h = make()
        h.notices.teachKeys = true
        const lines = findAll(h.card, "taughtKey")
        compare(lines.length, 5)
        compare(lines[0].Accessible.name, "Next and previous message: Up, Down")
        press(find(h.card, "allShortcuts"))
        compare(h.keysSpy.count, 1)
        press(find(h.card, "gotIt"))
        compare(h.notices.calls, ["gotIt"])
        verify(!h.card.visible)
    }

    // --- The writing window ---------------------------------------------------------------------------------

    function test_recovery() {
        const h = make()
        h.notes.recoveredText = "my-mail stopped unexpectedly. This is your text as of 09:51."
        h.notes.otherVersionText = "This draft was also changed on another device, at 10:04."
        h.notes.linkText = "The link wanted to attach a file. my-mail doesn't let links do that."
        const conflict = find(h.recovery, "otherVersionBar")
        compare(conflict.y, 0, "what has to be answered is first")
        verify(!find(conflict, "noticeDismiss").visible, "and stays until it is")
        press(conflict.actionButton)
        press(find(conflict, "noticeOther"))
        press(find(find(h.recovery, "recoveredBar"), "noticeDismiss"))
        press(find(find(h.recovery, "linkFileBar"), "noticeDismiss"))
        compare(h.notes.calls, ["showOtherVersion", "keepThisVersion", "dismissRecovered", "dismissLink"])
        verify(!h.recovery.visible)
    }

    // Each that is answered leaves the keyboard to the next, and the last one to the text.
    function test_recovery_by_keyboard() {
        const h = make()
        h.notes.recoveredText = "my-mail stopped unexpectedly. This is your text as of 09:51."
        h.notes.linkText = "The link wanted to attach a file. my-mail doesn't let links do that."
        let left = 0
        h.recovery.focusLeft.connect(() => ++left)
        const recovered = find(find(h.recovery, "recoveredBar"), "noticeDismiss")
        const refused = find(find(h.recovery, "linkFileBar"), "noticeDismiss")
        recovered.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => refused.activeFocus)
        compare(left, 0)
        wait(refused.hold.gap + 20)
        keyClick(Qt.Key_Space)
        tryVerify(() => left === 1)
        compare(h.notes.calls, ["dismissRecovered", "dismissLink"])
    }

    // While a bar stands it is said again when it says something else, and only then.
    function test_changed_words_are_said() {
        const h = make()
        const bar = find(h.bars, "repliesBar")
        const said = []
        bar.announced.connect(text => said.push(text))
        h.notices.repliesText = "Automatic replies on until Thu 08:00"
        tryCompare(said, "length", 1)
        h.notices.repliesText = "Automatic replies on until Fri 08:00"
        tryCompare(said, "length", 2)
        h.notices.repliesText = "Automatic replies on until Thu 08:00"
        h.notices.repliesText = "Automatic replies on until Fri 08:00"
        wait(20)
        compare(said, ["Automatic replies on until Thu 08:00", "Automatic replies on until Fri 08:00"])
        // It comes back: that is news again.
        h.notices.repliesText = ""
        wait(20)
        h.notices.repliesText = "Automatic replies on until Fri 08:00"
        tryCompare(said, "length", 3)
    }

    function test_toasts_say_what_they_are_about_data() {
        return [{ tag: "info" }, { tag: "clock" }]
    }

    function test_toasts_say_what_they_are_about(data) {
        const toast = createTemporaryQmlObject('import MyMail; Toast { visible: true }', testCase)
        toast.kind = data.tag
        toast.message = "1 message is still waiting to send"
        compare(findChild(toast.contentItem, "errorIcon").glyph, data.tag)
    }

    // --- A long conversation -------------------------------------------------------------------------------------

    Component {
        id: longComponent

        Column {
            property alias line: line
            property alias more: more
            property alias missing: missing
            property alias listMore: listMore
            property int orders: 0
            property int unfolds: 0

            width: 600
            spacing: 14

            ConversationLine {
                id: line

                width: parent.width
                text: "34 messages · 2 unread · Jonas, Mara, Priya and 5 more"
                orderText: "Oldest first"
                onOrderRequested: ++parent.orders
            }
            ConversationMore {
                id: more

                width: parent.width
                text: "Show 29 more messages, 24 November to 13 December"
                onUnfoldRequested: ++parent.unfolds
            }
            ConversationMissing {
                id: missing

                width: parent.width
                text: "12 of them aren't on this computer yet. They load when you're back online."
            }
            ConversationListMore {
                id: listMore

                width: parent.width
                text: "Show 29 more"
                onUnfoldRequested: ++parent.unfolds
            }
        }
    }

    function test_a_long_conversation() {
        const parts = createTemporaryObject(longComponent, testCase)
        const order = find(parts.line, "conversationOrder")
        press(order)
        compare(parts.orders, 1)
        press(parts.more)
        compare(parts.unfolds, 1)
        parts.more.forceActiveFocus(Qt.TabFocusReason)
        verify(parts.more.visualFocus)
        for (const key of [Qt.Key_Return, Qt.Key_Enter, Qt.Key_Right, Qt.Key_Space])
            keyClick(key)
        compare(parts.unfolds, 5)
        press(find(parts.listMore, "listMoreText"))
        compare(parts.unfolds, 6)
        parts.missing.text = ""
        verify(!parts.missing.visible)
    }

    function test_a_long_conversation_in_a_narrow_pane() {
        Session.textScale = 1.5
        const parts = createTemporaryObject(longComponent, testCase)
        const beside = parts.line.height
        parts.width = 260
        verify(parts.line.stacked)
        verify(parts.line.height > beside)
        const words = find(parts.more, "moreText")
        verify(words.lineCount > 1)
        verify(parts.more.height >= words.height)
        parts.line.orderText = ""
        verify(!find(parts.line, "conversationOrder").visible, "a short conversation has no other order")
    }

    // --- A menu's line that rests -------------------------------------------------------------------------------------

    Component {
        id: menuComponent

        ActionsMenu { name: "Message" }
    }
    Component {
        id: actionsComponent

        Core.Actions {}
    }

    function test_a_line_that_cannot_be_used_now() {
        const actions = createTemporaryObject(actionsComponent, testCase)
        const menu = createTemporaryObject(menuComponent, testCase)
        const chosen = []
        menu.chosen.connect(command => chosen.push(command))
        menu.show(actions.folderEntries(100), testCase, Qt.point(10, 10), true, false)
        tryVerify(() => menu.opened)
        const line = findChild(menu.contentItem, "menu-move-up")
        verify(!line.enabled)
        verify(findChild(menu.contentItem, "menu-move-down").enabled)
        press(line)
        compare(chosen, [])
        press(findChild(menu.contentItem, "menu-automatic-replies"))
        compare(chosen, ["automatic-replies"])
        for (const [row, count] of [[101, 6], [0, 2], [-1, 2]])
            compare(actions.folderEntries(row).length, count)
    }

    function findAll(item: var, name: string): var {
        const found = item.objectName === name ? [item] : []
        for (const child of item.children)
            found.push(...findAll(child, name))
        return found
    }
}
