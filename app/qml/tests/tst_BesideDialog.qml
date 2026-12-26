import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The cards about the calendar and the contacts beside a mail server (DESIGN §3.35).
TestCase {
    id: testCase

    name: "BesideDialog"
    width: 900
    height: 760
    visible: true
    when: windowShown

    Component {
        id: harness

        FocusScope {
            property alias dialog: dialog
            property alias beside: beside

            width: testCase.width
            height: testCase.height
            focus: true

            Core.BesideCard {
                id: beside
            }
            BesideDialog {
                id: dialog

                beside: beside
            }
        }
    }

    function shown(card: string): var {
        const h = createTemporaryObject(harness, testCase)
        h.beside.show(card)
        tryVerify(() => h.dialog.opened)
        return h
    }

    function part(h: var, name: string): var {
        const found = findChild(h.dialog, name) ?? findChild(h.dialog.contentItem, name)
        verify(found, name)
        return found
    }

    function type(field: var, words: string) {
        field.input.forceActiveFocus()
        for (const letter of words)
            keyClick(letter)
    }

    function test_it_is_there_as_long_as_there_is_a_card() {
        const h = createTemporaryObject(harness, testCase)
        verify(!h.dialog.visible)
        h.beside.show("confirm")
        tryVerify(() => h.dialog.opened)
        compare(part(h, "besideTitle").title, "Are your calendar and contacts here?")
        h.beside.shown = false
        tryVerify(() => !h.dialog.visible)
        compare(h.beside.calls, [])
    }

    // Asked for again while it fades away.
    function test_a_card_that_comes_while_the_last_fades_away() {
        const h = shown("password")
        part(h, "besidePassword").text = "abc"
        h.beside.shown = false
        tryVerify(() => h.dialog.keeper.leaving)
        h.beside.show("confirm")
        // Longer than the fade.
        wait(2 * Theme.fadeNormal + 50)
        verify(h.dialog.opened && !h.dialog.keeper.leaving)
        compare(h.beside.calls, [])
        compare(part(h, "besidePassword").text, "")
        verify(part(h, "besideButton-use").activeFocus)
    }

    function test_escape_closes_it_and_tells_the_core() {
        const h = shown("confirm")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        compare(h.beside.calls, ["close"])
    }

    function test_the_server_stands_out_and_nothing_goes_there_before_the_yes() {
        const h = shown("confirm")
        const words = part(h, "besideWords")
        verify(words.visible)
        verify(!part(h, "besideText").visible)
        const strong = words.words.filter(word => word.strong).map(word => word.text)
        compare(strong, ["dav.example.net"])
        const use = part(h, "besideButton-use")
        tryVerify(() => use.activeFocus)
        compare(use.variant, Button.Primary)
        keyClick(Qt.Key_Return)
        tryCompare(h.beside, "calls", ["press use"])
        mouseClick(part(h, "besideButton-leave"))
        mouseClick(part(h, "besideLink-enter"))
        tryCompare(h.beside, "calls", ["press use", "press leave", "press enter"])
    }

    function test_a_password_of_its_own() {
        const h = shown("password")
        const user = part(h, "besideUser")
        const password = part(h, "besidePassword")
        compare(user.text, "club@example.org")
        compare(password.label, "Password for dav.example.net")
        tryVerify(() => password.input.activeFocus)
        compare(password.input.echoMode, TextInput.Password)
        verify(!part(h, "besideAddress").visible)
        type(password, "abc")
        keyClick(Qt.Key_Return)
        compare(h.beside.calls, ["signIn club@example.org with a password"])
        // On its way: only the way out is open.
        h.beside.busyText = "Signing in to dav.example.net…"
        verify(!password.enabled)
        verify(!part(h, "besideButton-connect").enabled)
        verify(part(h, "besideButton-close").enabled)
        // It was wrong.
        h.beside.busyText = ""
        h.beside.fieldProblem = "The password wasn't accepted."
        verify(password.invalid)
    }

    function test_a_password_is_not_there_for_the_next_server() {
        const h = shown("password")
        const password = part(h, "besidePassword")
        type(password, "abc")
        h.beside.user = "ann"
        h.beside.fieldLabel = "Password for dav.example.com"
        compare(password.text, "")
        compare(part(h, "besideUser").text, "ann")
        type(password, "abc")
        h.beside.show("servers")
        compare(password.text, "")
        type(password, "abc")
        keyClick(Qt.Key_Escape)
        compare(h.beside.calls, ["back"])
        h.dialog.close()
        tryVerify(() => !h.dialog.visible)
        compare(password.text, "")
    }

    function test_servers_that_are_typed() {
        const h = shown("servers")
        const address = part(h, "besideAddress")
        tryVerify(() => address.input.activeFocus)
        compare(address.label, "Calendar server (CalDAV)")
        verify(!part(h, "besideContactsAddress").visible)
        type(address, "dav.example.net")
        type(part(h, "besideUser"), "ann")
        const connect = part(h, "besideButton-connect")
        connect.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.beside, "calls", ["connectTo dav.example.net ann"])
        // The contacts somewhere else have a password of theirs.
        const same = part(h, "sameServer")
        compare(same.value, CheckMark.On)
        same.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(same.value, CheckMark.Off)
        verify(part(h, "besideContactsAddress").visible)
        type(part(h, "besideContactsAddress"), "card.example.net")
        type(part(h, "besideContactsUser"), "bob")
        type(part(h, "besideContactsPassword"), "abc")
        keyClick(Qt.Key_Return)
        compare(h.beside.calls[1], "connectApart dav.example.net ann, card.example.net bob with a password")
    }

    function test_a_problem_has_its_details() {
        const h = shown("problem")
        compare(part(h, "besideTitle").glyph, "error")
        compare(part(h, "besideNote").text, "Nothing was sent.")
        verify(!part(h, "besideUser").visible)
        tryVerify(() => part(h, "besideButton-try-again").activeFocus)
    }

    // From one card to the next the fields are those of the new one.
    function test_the_user_name_is_there_after_the_question() {
        const h = shown("confirm")
        h.beside.show("password")
        compare(part(h, "besideUser").text, "club@example.org")
        tryVerify(() => part(h, "besidePassword").input.activeFocus)
    }

    function test_back_goes_back() {
        const h = shown("servers")
        const back = part(h, "besideBack")
        verify(back.visible)
        mouseClick(back)
        compare(h.beside.calls, ["back"])
        verify(h.dialog.visible)
    }
}
