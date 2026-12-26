pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Signed and encrypted mail in the reading pane (DESIGN §3.39): the marks, the panel that explains them, what stands over the text or
// in its place, and the frames of protected parts. The words are the boards', as the core writes them.
TestCase {
    id: testCase

    name: "Protection"
    when: windowShown
    visible: true
    width: 700
    height: 700

    Component {
        id: hostComponent

        FocusScope {
            property alias reading: reading
            property alias pane: pane

            width: 640
            height: 640

            Core.Reading { id: reading }
            Core.Commands { id: commands }
            ReadingPane {
                id: pane

                anchors.fill: parent
                reading: reading
                commands: commands
                htmlView: Component { Item { } }
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function cleanup() {
        Session.reset()
    }

    function make(kind, properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        host.reading.fill(kind)
        waitForRendering(host)
        return host
    }

    function all(item, name) {
        let found = item.objectName === name ? [item] : []
        for (const child of item.children)
            found = found.concat(all(child, name))
        return found
    }

    function shown(host, name) {
        return all(host.pane, name).filter(item => item.visible)
    }

    function one(host, name) {
        const found = shown(host, name)
        compare(found.length, 1, name)
        return found[0]
    }

    function protection(host) {
        return host.reading.get(0).protection
    }

    function change(host, changes) {
        host.reading.set(0, { protection: Object.assign({}, protection(host), changes) })
    }

    function test_an_ordinary_message_has_none_of_it() {
        const host = make("read")
        for (const name of ["protectionMark", "protectionNotice", "protectionFrame", "otherSender"])
            compare(shown(host, name).length, 0, name)
    }

    function test_the_marks_stand_in_line_with_the_name() {
        const host = make("signed")
        const marks = shown(host, "protectionMark")
        compare(marks.map(mark => mark.text), ["Encrypted", "Signed by Priya Raman"])
        compare(marks[1].Accessible.name, "Signed by Priya Raman, in order")
        compare(marks[1].Accessible.description, "Opens details")
        compare(marks[0].height, Theme.protectionMark)
        const name = findChild(host, "senderName")
        const icon = findChild(marks[0], "markIcon")
        compare(Math.round(icon.mapToItem(host, 0, 0).x), Math.round(name.mapToItem(host, 0, 0).x))
        // What is in order has no colour.
        verify(Qt.colorEqual(findChild(marks[1], "markIcon").color, Theme.textSoft))
        compare(shown(host, "protectionNotice").length, 0)
    }

    function test_a_mark_that_warns_has_its_colour_data() {
        return [{ tag: "changed", token: "warning" }, { tag: "somebody-else", token: "negative" }]
    }
    function test_a_mark_that_warns_has_its_colour(data) {
        const host = make(data.tag)
        verify(Qt.colorEqual(findChild(one(host, "protectionMark"), "markIcon").color, Theme[data.token]))
        verify(Qt.colorEqual(findChild(one(host, "protectionNotice"), "protectionNoticeIcon").color, Theme[data.token]))
    }

    function test_a_mark_opens_what_it_means() {
        const host = make("signed")
        const marks = shown(host, "protectionMark")
        const panel = findChild(host, "protectionPanel")
        mouseClick(marks[0])
        tryCompare(panel, "opened", true)
        verify(host.pane.engaged)
        compare(marks.map(mark => mark.shown), [true, false])
        compare(panel.width, Theme.protectionPanel)
        compare(panel.name, "Encrypted, and signed by Priya Raman")
        const lines = all(panel.contentItem, "protectionLineText").map(line => line.text)
        compare(lines.length, 4)
        compare(lines[0], "Only you, Lena Fischer and Priya can read the text and the files.")
        compare(findChild(panel.contentItem, "protectionFoot").text, "Certificate from Example Ltd, until 4 March 2028 · S/MIME")
        verify(panel.contentItem.Accessible.description.indexOf(lines[2]) >= 0)
        const link = all(panel.contentItem, "protectionLink")
        compare(link.map(one => one.text), ["Priya's certificate"])

        const button = all(panel.contentItem, "protectionLineButton").filter(one => one.visible)
        compare(button.length, 1)
        compare(button[0].text, "Look it up")
        compare(button[0].Accessible.description, "Asks Example Ltd's authority over the internet.")
        mouseClick(button[0])
        compare(host.reading.calls, ["actOnProtection 0 \"\" look-up"])
        // What comes of it is shown where it was asked for.
        verify(panel.opened)
        change(host, { lines: [host.reading.line("check", "Not withdrawn, looked up today at 09:41.", "", [])] })
        compare(all(panel.contentItem, "protectionLineText").length, 1)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        verify(!host.pane.engaged)
    }

    function test_the_panel_leads_to_trusting_a_company() {
        const host = make("untrusted")
        const panel = findChild(host, "protectionPanel")
        shown(host, "protectionMark")[0].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "opened", true)
        const button = all(panel.contentItem, "protectionLineButton").filter(one => one.visible)
        compare(button.map(one => one.text), ["Trust your company's certificate…"])
        verify(button[0].x + button[0].width <= panel.contentItem.width, "it fits")
        button[0].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(host.reading, "calls", ["actOnProtection 0 \"\" trust-company"])
    }

    function test_the_panel_leads_to_the_key() {
        const host = make("signed")
        const panel = findChild(host, "protectionPanel")
        shown(host, "protectionMark")[1].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "opened", true)
        const link = all(panel.contentItem, "protectionLink")[0]
        link.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        // The button is seen pressed first, then the step comes in the panel's place.
        tryCompare(host.reading, "calls", ["actOnProtection 0 \"\" show-key"])
        tryCompare(panel, "visible", false)
    }

    function test_the_keyboard_reaches_the_marks_and_comes_back() {
        const host = make("signed")
        const panel = findChild(host, "protectionPanel")
        findChild(host, "senderRow").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        const marks = shown(host, "protectionMark")
        verify(marks[0].activeFocus)
        keyClick(Qt.Key_Tab)
        verify(marks[1].activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Tab)
        verify(all(panel.contentItem, "protectionLineButton").some(button => button.activeFocus))
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        tryVerify(() => marks[1].activeFocus)
    }

    function test_the_panel_goes_with_its_message() {
        const host = make("signed")
        const panel = findChild(host, "protectionPanel")
        mouseClick(shown(host, "protectionMark")[0])
        tryCompare(panel, "opened", true)
        host.reading.fill("read")
        tryCompare(panel, "visible", false)
    }

    function test_what_does_this_mean_opens_the_panel() {
        const host = make("changed")
        const notice = one(host, "protectionNotice")
        mouseClick(findChild(notice, "protection-explain"))
        tryCompare(findChild(host, "protectionPanel"), "opened", true)
        compare(host.reading.calls, [])
    }

    function test_a_notice_stands_over_the_text() {
        const host = make("somebody-else")
        const notice = one(host, "protectionNotice")
        compare(findChild(notice, "protectionNoticeTitle").text, "The sender and the signature don't match")
        const body = one(host, "messageBody")
        verify(notice.mapToItem(host, 0, notice.height).y <= body.mapToItem(host, 0, 0).y)
        verify(notice.Accessible.name.startsWith("The sender and the signature don't match. It says it is from Priya Raman"))
        mouseClick(findChild(notice, "protection-junk"))
        compare(host.reading.calls, ["actOnProtection 0 \"\" junk"])
    }

    function test_a_message_that_stays_closed_shows_why_and_no_text() {
        const host = make("no-key")
        compare(shown(host, "messageBody").length, 0)
        const notice = one(host, "protectionNotice")
        for (const id of ["bring-in", "ask-again"])
            mouseClick(findChild(notice, "protection-" + id))
        compare(host.reading.calls, ["actOnProtection 0 \"\" bring-in", "actOnProtection 0 \"\" ask-again"])
        // There is no way round it.
        for (const button of all(notice, "").concat(shown(host, "protection-open-anyway")))
            verify(!/open anyway/i.test(button.text ?? ""))
    }

    function test_the_passphrase_unlocks_the_key() {
        const host = make("locked-key")
        const notice = one(host, "protectionNotice")
        const field = findChild(notice, "messagePassphrase")
        const unlock = findChild(notice, "messageUnlock")
        verify(!unlock.enabled)
        compare(field.input.echoMode, TextInput.Password)
        mouseClick(field.input)
        for (const letter of "abc")
            keyClick(letter)
        verify(unlock.enabled)
        mouseClick(findChild(notice, "messageKeyKept"))
        field.input.forceActiveFocus()
        keyClick(Qt.Key_Return)
        compare(host.reading.calls, ["unlockKey 0 \"\" abc true"])

        // While it is tried nothing is sent twice, and a wrong one is said at the field, which keeps the keyboard.
        const locked = protection(host).notices[0]
        change(host, { notices: [Object.assign({}, locked, { busy: true, piece: "2" })] })
        keyClick(Qt.Key_Return)
        compare(host.reading.calls.length, 1)
        compare(field.text, "", "it was used")
        change(host, { notices: [Object.assign({}, locked, { piece: "2", problem: "That isn't the passphrase of this key." })] })
        compare(field.problem, "That isn't the passphrase of this key.")
        verify(field.input.activeFocus)
        // Another message, part or key, or the same after a "no": what was typed was for that one only.
        field.text = "abc"
        change(host, { notices: [Object.assign({}, locked, { piece: "3" })] })
        compare(field.text, "")
        field.text = "abc"

        // It opened: nothing that was typed is left, and the keyboard goes on at the message.
        change(host, { notices: [] })
        compare(field.text, "")
        tryVerify(() => findChild(host, "senderRow").activeFocus)
    }

    function test_which_key() {
        const host = make("which-key")
        const notice = one(host, "protectionNotice")
        const keys = findChild(notice, "keyChoices")
        compare(keys.labels.length, 3)
        compare(keys.currentIndex, 0)
        const codes = all(keys, "radioCode").filter(code => code.visible).map(code => code.text)
        compare(codes, ["9A7E 41C0"])
        keys.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(keys.currentIndex, 1)
        compare(host.reading.calls, [])
        keyClick(Qt.Key_Return)
        compare(host.reading.calls, ["tryKey 0 \"\" 1"])

        // It didn't open: the next one is chosen, and the first one is again when that is what is left.
        const asked = protection(host).notices[0]
        const choices = asked.choices.map((choice, at) => at === 1 ? Object.assign({}, choice, { note: choice.note + " · Tried" }) : choice)
        change(host, { notices: [Object.assign({}, asked, { choices: choices, chosen: 0,
            text: "It didn't open with this key. It may be for another one, or damaged." })] })
        compare(keys.currentIndex, 0)
        verify(keys.activeFocus)
        mouseClick(findChild(notice, "tryKey"))
        compare(host.reading.calls[1], "tryKey 0 \"\" 0")
    }

    function test_a_protected_part_has_a_frame_of_its_own() {
        const host = make("partly")
        const frames = shown(host, "protectionFrame")
        compare(frames.length, 2)
        compare(findChild(frames[0], "protectionFrameHeading").text, "Encrypted part · not signed")
        verify(Qt.colorEqual(frames[0].border.color, Theme.borderStrong))
        const text = findChild(frames[0], "protectedText")
        verify(text.bodyText.startsWith("The door code"))
        compare(text.linkRanges(), [31, 25])
        text.linkActivated("https://example.com/doors")
        compare(host.reading.calls, ["openLink 0 https://example.com/doors"])
        // What is outside stays outside.
        verify(one(host, "messageBody").mapToItem(host, 0, 0).y < frames[0].mapToItem(host, 0, 0).y)

        mouseClick(findChild(frames[1], "openProtectedPart"))
        compare(host.reading.calls[1], "actOnProtection 0 \"2\" open-part")
    }

    function test_a_part_that_can_t_be_opened_says_why_in_its_frame() {
        const host = make("partly")
        const frames = protection(host).frames
        change(host, { frames: [frames[0], Object.assign({}, frames[1], { actions: [],
            notices: [host.reading.said({ title: "Unlock your key to read this", icon: "lock", asks: true })] })] })
        const notice = findChild(shown(host, "protectionFrame")[1], "protectionNotice")
        verify(notice.visible)
        notice.unlockRequested("words", false)
        compare(host.reading.calls, ["unlockKey 0 \"2\" words false"])
    }

    function test_pictures_never_load_in_encrypted_mail() {
        const host = make("never-pictures")
        const bar = one(host, "picturesBar")
        compare(findChild(bar, "picturesText").text,
                "Pictures from the internet are never shown in encrypted mail. Attached pictures are.")
        compare(all(bar, "picturesOnce").filter(button => button.visible).length, 0)
        compare(all(bar, "picturesAlways").filter(button => button.visible).length, 0)
        compare(bar.height, Theme.control + 2 * Theme.space4)
    }

    function test_another_sender_inside_is_named() {
        const host = make("signed")
        change(host, { otherSender: "Inside, this message names another sender: p.raman@example.net." })
        verify(one(host, "otherSender").text.endsWith("p.raman@example.net."))
    }

    function test_nothing_is_cut_in_a_narrow_pane_data() {
        return ["signed", "somebody-else", "locked-key", "no-key", "which-key", "partly", "never-pictures"].map(kind => ({ tag: kind }))
    }
    function test_nothing_is_cut_in_a_narrow_pane(data) {
        Session.textScale = 1.5
        const host = make(data.tag, { width: 300 })
        for (const name of ["protectionMark", "protectionNotice", "protectionFrame", "tryKey", "messageUnlock", "protection-ask-again"]) {
            for (const item of shown(host, name)) {
                const left = item.mapToItem(host, 0, 0).x
                verify(left >= 0 && left + item.width <= host.width, name)
            }
        }
    }
}
