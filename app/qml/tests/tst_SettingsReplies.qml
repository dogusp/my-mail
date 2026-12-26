import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Automatic replies (DESIGN §3.22) in the dialog, driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "SettingsReplies"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            property alias dialog: dialog
            property alias settings: settings
            property alias replies: replies
            property alias day: day
            property alias times: times
            property alias zones: zones

            width: testCase.width
            height: testCase.height

            Core.Settings {
                id: settings

                section: sections.indexOf("Automatic replies")
            }
            Core.Accounts { id: accounts }
            Core.SignIn { id: signIn }
            Core.RepliesDay { id: day }
            Core.RepliesTimes { id: times }
            Core.RepliesZones { id: zones }
            Core.Replies {
                id: replies

                day: day
                times: times
                zones: zones
            }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                replies: replies
            }
        }
    }

    function make(what: string): var {
        const h = createTemporaryObject(harness, testCase)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        // Where the pages come first (DESIGN §3.44).
        if (h.dialog.narrow) {
            keyClick(Qt.Key_Return)
            waitForRendering(h.dialog.contentItem)
        }
        compare(h.replies.calls, ["open"], "the page is read when it opens")
        if (what === "between")
            h.replies.setMode(2)
        else if (what.length > 0)
            h.replies.show(what)
        h.replies.calls = []
        return h
    }

    function cleanup() {
        Session.reset()
        testCase.Window.window.width = testCase.width
    }

    function find(h: var, name: string): var {
        const item = findChild(h.dialog.contentItem, name)
        verify(item, name)
        return item
    }

    function tabTo(item: var) {
        for (let step = 0; step < 40 && !item.activeFocus; ++step)
            keyClick(Qt.Key_Tab)
        verify(item.activeFocus, item + " is reached with Tab")
    }

    // After the page has laid itself out: a click goes where the control is.
    function press(item: var) {
        verify(waitForPolish(testCase.Window.window))
        mouseClick(item)
    }

    function test_off_shows_only_the_modes() {
        const h = make("")
        verify(!find(h, "replyBox").visible)
        verify(!find(h, "replyDates").visible)
        verify(!find(h, "replySave").visible)
        compare(find(h, "replyFoot").text, "Every app that uses this account shows the same.")
        tabTo(find(h, "replyMode"))
        keyClick(Qt.Key_Right)
        compare(h.replies.calls, ["setMode 1"])
        verify(find(h, "replyBox").visible)
        verify(!find(h, "replyDates").visible)
        verify(!find(h, "replyFormats").pictures)
        keyClick(Qt.Key_Right)
        verify(find(h, "replyDates").visible)
    }

    function test_nothing_goes_out_before_the_button() {
        const h = make("between")
        const editor = find(h, "replyEditor")
        tabTo(editor)
        keyClick("x")
        verify(editor.dirty)
        verify(!h.replies.calls.includes("save"))
        tryVerify(() => h.replies.calls.some(call => call.startsWith("setHtml")), 2000, "the core hears of it when the typing rests")
        verify(!editor.dirty)
        tabTo(find(h, "replySave"))
        keyClick(Qt.Key_Space)
        compare(h.replies.calls[h.replies.calls.length - 1], "save")
    }

    function test_what_is_typed_is_kept_first_data() {
        return [
            { tag: "saving", act: h => press(find(h, "replySave")), last: "save" },
            { tag: "the other text", act: h => press(find(h, "replyText1")), last: "selectText 1" },
            { tag: "the other account", act: h => press(findChild(find(h, "replyAccounts"), "tabLabel").parent.parent.children[1]), last: "selectAccount 1" },
            { tag: "closing", act: h => h.dialog.showSection(0), last: "close" }
        ]
    }

    function test_what_is_typed_is_kept_first(data) {
        const h = make("between")
        const editor = find(h, "replyEditor")
        editor.forceActiveFocus()
        keyClick("x")
        data.act(h)
        const calls = h.replies.calls
        compare(calls[calls.length - 1], data.last)
        verify(calls[calls.length - 2].startsWith("setHtml"), calls.join(", "))
    }

    // A page that is read anew while somebody types does not take the typing away.
    function test_what_is_typed_stands_when_the_text_is_replaced() {
        const h = make("between")
        const editor = find(h, "replyEditor")
        editor.forceActiveFocus()
        keyClick("x")
        const typed = editor.html()
        h.replies.html = "Something else"
        h.replies.contentReplaced()
        compare(editor.html(), typed)
        verify(h.replies.calls[h.replies.calls.length - 1].startsWith("setHtml"), "the core hears of it")
        // Nothing is typed: the other text comes.
        h.replies.contentReplaced()
        verify(editor.html().includes("Something else"))
    }

    function test_the_caret_stays_when_another_device_changed_the_text() {
        const h = make("between")
        const editor = find(h, "replyEditor")
        // The stand-in leaves the document as it is; here the caret needs a text to stand in.
        const fill = () => { editor.text = Editor.texts[Editor.texts.length - 1].html }
        Editor.textsChanged.connect(fill)
        h.replies.html = "Something else"
        h.replies.contentReplaced()
        editor.forceActiveFocus()
        editor.cursorPosition = 6
        h.replies.html = "Something quite else"
        h.replies.contentReplaced()
        verify(editor.html().includes("quite"))
        compare(editor.cursorPosition, 6)
        h.replies.html = "Some"
        h.replies.contentReplaced()
        compare(editor.cursorPosition, 4, "no further than there is text")
        verify(editor.activeFocus)
        // The other text is read from its start.
        editor.cursorPosition = 3
        h.replies.selectText(1)
        compare(editor.cursorPosition, 0)
        Editor.textsChanged.disconnect(fill)
    }

    function test_what_is_typed_is_handed_over_before_another_account_comes() {
        const h = make("between")
        const editor = find(h, "replyEditor")
        editor.forceActiveFocus()
        keyClick("x")
        h.replies.leaving()
        verify(h.replies.calls[h.replies.calls.length - 1].startsWith("setHtml"), h.replies.calls.join(", "))
    }

    function test_discarding_drops_what_is_typed() {
        const h = make("changed")
        const editor = find(h, "replyEditor")
        editor.forceActiveFocus()
        keyClick("x")
        h.replies.canDiscard = true
        tabTo(find(h, "replyDiscard"))
        h.replies.calls = []
        editor.dirty = true
        keyClick(Qt.Key_Space)
        compare(h.replies.calls, ["discard"])
        verify(!editor.dirty)
        wait(Theme.typingRest + 50)
        compare(h.replies.calls, ["discard"])
    }

    function test_the_other_text() {
        const h = make("between")
        const names = find(h, "replyTexts")
        tabTo(names)
        keyClick(Qt.Key_Down)
        compare(h.replies.calls, ["selectText 1"])
        const audience = find(h, "replyAudience")
        verify(audience.visible)
        press(find(h, "copyOtherText"))
        compare(h.replies.calls, ["selectText 1", "copyOther"])
        tabTo(audience)
        keyClick(Qt.Key_Return)
        const menu = findChild(audience, "dropDownMenu")
        tryVerify(() => menu.opened)
        verify(menu.itemAt(0).height >= Theme.menuRowTall)
        compare(menu.itemAt(1).Accessible.description, "Only people in this account's contacts")
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !menu.visible)
        compare(h.replies.audience, 2)
        compare(find(h, "replyUnheard").text, "People outside your organisation get no automatic reply.")
        verify(!find(h, "replyFormats").visible)
        verify(!find(h, "copyOtherText").visible)
        tryVerify(() => audience.activeFocus, 500, "back on the choice")
        keyClick(Qt.Key_Backtab)
        verify(names.activeFocus, "the focus is at " + testCase.Window.window.activeFocusItem)
        keyClick(Qt.Key_Up)
        verify(!audience.visible)
        verify(find(h, "replyEditor").visible)
    }

    function test_a_personal_account_has_one_text() {
        const h = make("personal")
        verify(!find(h, "replyTexts").visible)
        verify(!find(h, "replyAudience").visible)
        verify(find(h, "replyEditor").visible)
        compare(find(h, "replyEditor").name, "Automatic reply")
    }

    // Google can narrow who gets it. It is said under the text, and the button stays in sight.
    function test_whom_google_narrows_it_to_is_said_under_the_text() {
        const h = make("personal")
        const line = find(h, "replyNarrowed")
        verify(!line.visible)
        h.replies.show("google")
        verify(line.visible)
        compare(line.text, "At Google it is set that only your contacts get this.")
        verify(waitForPolish(testCase.Window.window))
        const box = find(h, "replyBox")
        verify(line.y >= box.y + box.height)
        const save = find(h, "replySave")
        verify(save.mapToItem(null, 0, 0).y >= line.mapToItem(null, 0, line.height).y)
        h.replies.setMode(0)
        verify(!line.visible)
    }

    function test_choosing_a_day() {
        const h = make("between")
        const button = find(h, "fromDay")
        tabTo(button)
        keyClick(Qt.Key_Return)
        const popup = h.dialog.page.children[0] ? findChild(find(h, "replyDates"), "dayPopup") : null
        tryVerify(() => popup.opened)
        compare(h.day.calls, ["open from"])
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(h.day.calls, ["open from", "takeDay 2026-12-19"])
        tryVerify(() => !popup.visible)
        verify(button.activeFocus)
        tabTo(find(h, "untilDay"))
        keyClick(Qt.Key_Return)
        tryVerify(() => popup.opened)
        compare(h.day.calls[2], "open until")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.visible)
        verify(h.dialog.opened, "Esc closes only the month")
    }

    function test_choosing_a_time() {
        const h = make("between")
        const button = find(h, "untilTime")
        tabTo(button)
        keyClick(Qt.Key_Return)
        const popup = findChild(find(h, "replyDates"), "timePopup")
        tryVerify(() => popup.opened)
        const field = findChild(popup.contentItem, "replyTimeField")
        tryVerify(() => field.activeFocus)
        compare(field.value, "08:00")
        keyClick(Qt.Key_Down)
        compare(h.times.value, "08:30")
        field.selectAll()
        for (const key of "99")
            keyClick(key)
        verify(field.invalid)
        keyClick(Qt.Key_Return)
        verify(popup.opened, "what is no time is not taken")
        field.selectAll()
        for (const key of "915")
            keyClick(key)
        keyClick(Qt.Key_Backspace)
        keyClick(Qt.Key_Backspace)
        keyClick(Qt.Key_Return)
        compare(h.times.calls[h.times.calls.length - 1], "take 09:00")
        tryVerify(() => !popup.visible)
        verify(button.activeFocus)
    }

    function test_choosing_a_zone() {
        const h = make("between")
        const button = find(h, "zoneButton")
        tabTo(button)
        keyClick(Qt.Key_Return)
        const popup = findChild(find(h, "replyDates"), "zonePopup")
        tryVerify(() => popup.opened)
        const field = findChild(popup.contentItem, "zoneField")
        tryVerify(() => field.activeFocus)
        for (const key of "lis")
            keyClick(key)
        compare(findChild(popup.contentItem, "zoneList").count, 3)
        keyClick(Qt.Key_Return)
        compare(h.zones.calls, ["open", "search l", "search li", "search lis", "choose Lisbon"])
        tryVerify(() => !popup.visible)
        verify(button.activeFocus)
    }

    function test_a_wrong_end() {
        const h = make("between")
        h.replies.dateProblem = "The end is before the start."
        verify(find(h, "dateProblem").visible)
        verify(find(h, "untilDay").invalid)
        compare(find(h, "untilDay").Accessible.description, "The end is before the start.")
        verify(!find(h, "fromDay").invalid)
        press(find(h, "replySave"))
        verify(find(h, "untilDay").activeFocus, "the button leads to what is wrong")
    }

    function test_pages_instead_of_the_form_data() {
        return [
            { tag: "loading", action: "" },
            { tag: "failed", action: "Try again" },
            { tag: "not-allowed", action: "Open Outlook on the web" }
        ]
    }

    function test_pages_instead_of_the_form(data) {
        const h = make(data.tag)
        verify(!find(h, "replyMode").visible, "never a form that looks as if it were off")
        verify(!find(h, "replyBox").visible)
        verify(!find(h, "replyFoot").visible)
        compare(find(h, "repliesLoading").visible, data.tag === "loading")
        const page = find(h, "repliesPage")
        compare(page.visible, data.tag !== "loading")
        if (data.action.length === 0)
            return
        compare(page.button.text, data.action)
        tabTo(page.button)
        keyClick(Qt.Key_Space)
        compare(h.replies.calls, ["act"])
    }

    function test_offline_it_can_only_be_read() {
        const h = make("offline")
        verify(find(h, "repliesNotice").visible)
        verify(!find(h, "replyMode").enabled)
        verify(!find(h, "replyFormats").visible)
        const editor = find(h, "replyEditor")
        verify(editor.readOnly)
        editor.forceActiveFocus()
        Editor.calls = []
        keyClick("x")
        keyClick(Qt.Key_B, Qt.ControlModifier)
        keyClick(Qt.Key_V, Qt.ControlModifier)
        verify(!editor.dirty)
        verify(!Editor.calls.some(call => /toggle|paste/.test(call)), Editor.calls.join(", "))
        keyClick(Qt.Key_Tab)
        verify(!editor.activeFocus)
    }

    function test_a_text_that_is_not_whole_says_so() {
        const h = make("on")
        const bar = find(h, "replyMissing")
        const box = find(h, "replyBox")
        const above = () => box.mapToItem(h.dialog.page, 0, 0).y
        waitForRendering(h.dialog.page)
        const alone = above()
        verify(!bar.visible)
        h.replies.textMissing = "This text is too long to show in full here, so a part of it is missing."
        tryVerify(() => bar.visible && above() > alone)
        verify(bar.mapToItem(h.dialog.page, 0, bar.height).y <= above(), "over the text, not on it")
        compare(bar.Accessible.name, h.replies.textMissing)
        verify(!find(h, "replyEditor").readOnly, "it can be changed")
        h.replies.textMissing = ""
        tryVerify(() => above() === alone, 5000, "it goes back: " + above() + ", " + alone)
    }

    function test_pasted_words_that_stand_for_more_are_told() {
        const h = make("on")
        Editor.held = "part"
        find(h, "replyEditor").pasteFrom(false, false)
        verify(h.replies.calls.includes("pastedInPart"))
        Editor.held = ""
    }

    // "My contacts" leads to them (DESIGN §3.22).
    function test_the_contacts_are_one_press_away() {
        const h = make("between")
        h.replies.selectText(1)
        const link = find(h, "showContacts")
        verify(!link.visible, "it is about anyone")
        h.replies.audience = 1
        verify(link.visible)
        // The word the place has everywhere.
        compare(link.text, "Contacts")
        const asked = createTemporaryObject(askedComponent, testCase, { target: h.dialog })
        tabTo(find(h, "replyAudience"))
        keyClick(Qt.Key_Tab)
        verify(link.visualFocus)
        keyClick(Qt.Key_Space)
        compare(asked.count, 1)
    }

    Component {
        id: askedComponent

        SignalSpy { signalName: "contactsRequested" }
    }

    function test_a_failed_save() {
        const h = make("refused")
        const notice = find(h, "repliesNotice")
        verify(notice.visible)
        press(notice.actionButton)
        compare(h.replies.calls, ["act"])
        const save = find(h, "replySave")
        const bottom = save.mapToItem(h.dialog.page, 0, save.height).y
        verify(bottom <= h.dialog.page.height, "the button is in sight beside the notice: " + bottom)
    }

    function test_accounts_that_answer_have_a_dot() {
        const h = make("on")
        const tabs = find(h, "replyAccounts")
        const dots = tabs.contentItem.children.filter(tab => findChild(tab, "tabDot")).map(tab => findChild(tab, "tabDot").visible)
        compare(dots, [true, false])
        h.replies.accountTitles = ["Work"]
        verify(!tabs.visible, "one account needs no tabs")
    }

    // Entered while it is still being read there is nothing in it for the keyboard: that waits on the way
    // back (DESIGN §3.44), and stays there when the page comes.
    function test_entered_before_it_is_read_data() {
        return [{ tag: "failed", state: "failed" }, { tag: "form", state: "form" }]
    }
    function test_entered_before_it_is_read(data) {
        testCase.Window.window.width = 500
        const h = createTemporaryObject(harness, testCase)
        h.replies.state = "loading"
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        h.replies.accountTitles = ["Work"]
        h.replies.accountsOn = [false]
        verify(h.dialog.narrow)
        keyClick(Qt.Key_Return)
        verify(h.dialog.backButton.activeFocus)
        h.replies.state = data.state
        waitForRendering(h.dialog.contentItem)
        verify(h.dialog.backButton.activeFocus)
        keyClick(Qt.Key_Escape)
        verify(h.dialog.navigation.activeFocus)
    }

    function test_narrow_and_large_data() {
        return [{ tag: "80 %", scale: 0.8, width: 1000 }, { tag: "narrow", scale: 1, width: 560 },
                { tag: "150 %", scale: 1.5, width: 1000 }, { tag: "200 % narrow", scale: 2, width: 640 }]
    }

    function test_narrow_and_large(data) {
        const window = testCase.Window.window
        Session.textScale = data.scale
        window.width = data.width
        const h = make("between")
        h.replies.selectText(1)
        h.replies.audience = 1
        h.replies.canDiscard = true
        const page = h.dialog.page
        verify(waitForPolish(testCase.Window.window))
        for (const name of ["fromDay", "fromTime", "untilTime", "zoneButton", "replyAudience", "showContacts", "copyOtherText", "replyEditor",
                            "replySave", "replyFoot"]) {
            const control = find(h, name)
            const left = control.mapToItem(page, 0, 0).x
            verify(left >= 0 && left + control.width <= page.width + 1, name + ": " + left + "+" + control.width)
            verify(control.width > 40, name + " can be used: " + control.width)
        }
        const save = find(h, "replySave")
        const end = save.mapToItem(page.contentItem, 0, save.height).y
        verify(end <= page.contentHeight, "nothing is cut off: " + end + " of " + page.contentHeight)
    }
}
