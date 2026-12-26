import QtQuick
import QtTest
import MyMail

// The copy box and the text field (DESIGN §3.3).
TestCase {
    id: testCase

    name: "CopyBox"
    width: 700
    height: 400
    visible: true
    when: windowShown

    Component {
        id: boxComponent

        CopyBox {
            x: 20
            y: 20
            width: 468
            text: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=31fc2592-a617-428d-94d9-d556bbd1859e&response_type=code&state=abc"
        }
    }

    Component {
        id: fieldComponent

        TextField {
            x: 20
            y: 20
            width: 228
            label: "Application (client) ID"
            placeholder: "xxxxxxxx-xxxx-…"
        }
    }

    function cleanup() {
        Session.reset()
    }

    function test_look_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_look(data) {
        Session.dark = data.dark
        const box = createTemporaryObject(boxComponent, testCase)
        verify(Qt.colorEqual(box.color, Theme.window))
        verify(Qt.colorEqual(box.border.color, Theme.border))
        compare(box.radius, Theme.radiusCard)
        const text = findChild(box, "copyBoxText")
        compare(text.textStyle, Label.Mono)
        verify(Qt.colorEqual(text.color, Theme.textSoft))
        compare(text.elide, Text.ElideMiddle)
        compare(text.lineCount, 1)
        compare(text.x, Theme.copyBoxPaddingLeft - Theme.copyBoxPaddingLeft, "inside the padding")
        compare(box.button.size, Button.Compact)
        compare(box.button.text, "Copy")
        compare(box.height, box.button.height + Theme.copyBoxPaddingTop + Theme.copyBoxPaddingBottom)
        const right = box.button.mapToItem(box, box.button.width, 0).x
        compare(right, box.width - Theme.copyBoxPaddingRight)
    }

    // What is wrong is said by the field itself, whoever finds it: when it comes, and again when it is something else.
    function test_a_problem_is_said() {
        const field = createTemporaryObject(fieldComponent, testCase)
        const said = []
        field.announced.connect(text => said.push(text))
        field.problem = "This isn't an ID."
        tryVerify(() => said.length === 1)
        field.problem = "It is too short."
        tryVerify(() => said.length === 2)
        compare(said, ["This isn't an ID.", "It is too short."])
        field.problem = ""
        wait(20)
        field.visible = false
        field.problem = "Nobody sees this."
        wait(20)
        field.visible = true
        field.problem = ""
        field.saysProblem = false
        field.problem = "Its owner says this."
        wait(20)
        compare(said.length, 2)
    }

    function test_copy_says_copied_for_a_while() {
        const box = createTemporaryObject(boxComponent, testCase, { buttonName: "Copy the sign-in link" })
        let asked = 0
        box.copyRequested.connect(() => asked++)
        compare(box.button.Accessible.name, "Copy the sign-in link")
        mouseClick(box.button)
        compare(asked, 1)
        compare(box.button.text, "Copied")
        compare(box.button.Accessible.name, "Copied")
        verify(box.showingCopied)
        mouseClick(box.button)
        compare(asked, 2, "copying again restarts the feedback")
        tryCompare(box.button, "text", "Copy", Theme.copiedFeedback + 500)
        compare(box.button.Accessible.name, "Copy the sign-in link")
    }

    function test_wrapping() {
        const box = createTemporaryObject(boxComponent, testCase,
                                          { wrapping: true, buttonText: "Copy details",
                                            text: "token endpoint: HTTP 500\nerror: server_error\n2026-12-15 13:42:07 UTC" })
        const text = findChild(box, "copyBoxText")
        compare(text.lineCount, 3)
        compare(text.lineHeight, Theme.monoWrapLine)
        verify(box.button.y > text.y + text.height - 1, "the button sits under the text")
        compare(box.button.x, 0)
        compare(box.button.text, "Copy details")
    }

    function test_field() {
        const field = createTemporaryObject(fieldComponent, testCase)
        compare(field.input.height, Theme.controlLg)
        compare(field.input.leftPadding, Theme.space10)
        verify(Qt.colorEqual(field.input.background.color, Theme.window))
        verify(Qt.colorEqual(field.input.background.border.color, Theme.border))
        compare(field.input.background.radius, Theme.radiusControl)
        compare(field.input.placeholderText, "xxxxxxxx-xxxx-…")
        verify(Qt.colorEqual(field.input.placeholderTextColor, Theme.muted), "readable: 4.5:1")
        field.enabled = false
        verify(Qt.colorEqual(field.input.placeholderTextColor, Theme.faint))
        field.enabled = true
        compare(field.input.Accessible.role, Accessible.EditableText)
        compare(field.input.Accessible.name, "Application (client) ID")
        verify(Qt.colorEqual(findChild(field, "fieldLabel").color, Theme.muted))
        compare(findChild(field, "fieldLabel").textStyle, Label.Sm)
        verify(!findChild(field, "fieldProblem").visible)
        compare(field.input.font.family, Theme.fontFamily)
        field.mono = true
        compare(field.input.font.family, Theme.monoFontFamily)
        compare(field.input.font.pixelSize, Theme.mono)
    }

    function test_field_problem_and_focus() {
        const field = createTemporaryObject(fieldComponent, testCase)
        let accepted = 0
        field.accepted.connect(() => accepted++)
        mouseClick(field.input)
        verify(field.input.activeFocus, "a field takes the focus on click")
        verify(findChild(field.input.background, "focusRing").visible, "and shows it")
        keyClick("a")
        compare(field.text, "a")
        keyClick(Qt.Key_Return)
        compare(accepted, 1)
        field.problem = "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
        verify(field.invalid)
        verify(findChild(field, "fieldProblem").visible)
        verify(Qt.colorEqual(findChild(field, "fieldProblem").color, Theme.negative))
        verify(Qt.colorEqual(field.input.background.border.color, Theme.negative))
        compare(field.input.Accessible.description, field.problem)
        verify(findChild(field, "fieldProblem").lineCount > 1, "a long problem wraps")
    }

    function test_field_disabled() {
        const field = createTemporaryObject(fieldComponent, testCase, { enabled: false })
        verify(Qt.colorEqual(field.input.color, Theme.faint))
        mouseClick(field.input)
        verify(!field.input.activeFocus)
    }
}
