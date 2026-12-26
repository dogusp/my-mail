pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import MyMail

// What is higher than its place can be read without a mouse (DESIGN §4.3, §5): a page, a text that is a stop of its own, and a dialog in a
// window that is lower than its words.
TestCase {
    id: testCase

    name: "KeyScroll"
    width: 600
    height: 500
    visible: true
    when: windowShown

    Component {
        id: pageComponent

        FocusScope {
            property alias page: page
            property alias upper: upper
            property alias lower: lower

            width: 300
            height: 200

            ScrollPage {
                id: page

                anchors.fill: parent
                followed: column
                contentHeight: column.height

                Column {
                    id: column

                    Button { id: upper; text: "Top" }
                    Item { width: 100; height: 900 }
                    Button { id: lower; text: "Bottom" }
                }
            }
        }
    }

    Component {
        id: textComponent

        FocusScope {
            property alias scroller: scroller
            property alias button: button
            property alias words: words

            width: 300
            height: 200

            KeyScroller {
                id: scroller

                anchors.fill: parent
                objectBase: "text"

                Item { id: words; width: 100; height: 900 }
                Button { id: button; text: "Inside" }
            }
        }
    }

    Component {
        id: dialogComponent

        ConfirmDialog {
            title: "Delete this?"
            message: "What is said here is long. ".repeat(60)
            actionText: "Delete"
        }
    }

    Component {
        id: fieldComponent

        FocusScope {
            property alias page: page
            property alias line: line
            property alias text: text

            width: 300
            height: 200

            ScrollPage {
                id: page

                anchors.fill: parent
                followed: column
                contentHeight: column.height

                Column {
                    id: column

                    TextInput { id: line; width: 200; height: 30; text: "one line" }
                    TextEdit { id: text; width: 200; height: 30; textFormat: Text.PlainText; text: "a text" }
                    Item { width: 100; height: 900 }
                }
            }
        }
    }

    Component {
        id: stepComponent

        KeyStep {
            property alias button: button

            width: 300
            height: 200
            keys: ({ title: "This can't be undone" })
            buttons: Button { id: button; text: "Remove" }

            Item { width: 100; height: 900 }
        }
    }

    function cleanup() {
        const window = testCase.Window.window
        window.width = testCase.width
        window.height = testCase.height
        Session.reset()
    }

    function test_a_page_scrolls_from_any_button_in_it() {
        const host = createTemporaryObject(pageComponent, testCase)
        const page = host.page
        const end = page.contentHeight - page.height
        host.upper.forceActiveFocus(Qt.TabFocusReason)
        compare(page.contentY, 0)
        keyClick(Qt.Key_Down)
        compare(page.contentY, Theme.space40)
        keyClick(Qt.Key_Up)
        compare(page.contentY, 0)
        keyClick(Qt.Key_PageDown)
        compare(page.contentY, page.height - Theme.space40)
        keyClick(Qt.Key_PageUp)
        compare(page.contentY, 0)
        keyClick(Qt.Key_End)
        compare(page.contentY, end)
        keyClick(Qt.Key_Home)
        compare(page.contentY, 0)
        keyClick(Qt.Key_Down, Qt.ControlModifier)
        compare(page.contentY, 0, "a shortcut is somebody else's")
        // What the keyboard goes to comes into sight.
        host.lower.forceActiveFocus(Qt.TabFocusReason)
        verify(page.contentY > 0)
        verify(host.lower.mapToItem(page, 0, host.lower.height).y <= page.height + 0.5)
    }

    function test_a_page_with_room_leaves_the_keys_alone() {
        const host = createTemporaryObject(pageComponent, testCase, { height: 1200 })
        const page = host.page
        const event = { key: Qt.Key_Down, modifiers: Qt.NoModifier }
        verify(!page.scrollWith(event))
        host.height = 200
        verify(page.scrollWith(event))
        page.contentY = page.contentHeight - page.height
        verify(!page.scrollWith(event), "at its end they are anybody's again")
    }

    function test_a_text_is_a_stop_while_it_is_too_high() {
        const host = createTemporaryObject(textComponent, testCase)
        const scroller = host.scroller
        compare(scroller.focusPolicy, Qt.TabFocus)
        scroller.forceActiveFocus(Qt.TabFocusReason)
        verify(scroller.visualFocus)
        keyClick(Qt.Key_Space)
        compare(scroller.view.contentY, scroller.view.height - Theme.space40)
        keyClick(Qt.Key_End)
        compare(scroller.view.contentY, scroller.view.contentHeight - scroller.view.height)
        keyClick(Qt.Key_Home)
        compare(scroller.view.contentY, 0)
        // From a button in it, too.
        host.button.forceActiveFocus(Qt.TabFocusReason)
        const at = scroller.view.contentY
        verify(at > 0)
        keyClick(Qt.Key_Up)
        compare(scroller.view.contentY, at - Theme.space40)
        scroller.toTop()
        compare(scroller.view.contentY, 0)
        host.words.height = 20
        tryCompare(scroller, "focusPolicy", Qt.NoFocus)
    }

    // A field leaves Up and Down, Page Up and Page Down to what is around it: that doesn't move while somebody writes.
    function test_a_page_stands_still_while_one_writes() {
        const host = createTemporaryObject(fieldComponent, testCase)
        const page = host.page
        for (const field of [host.line, host.text]) {
            field.readOnly = false
            field.forceActiveFocus(Qt.TabFocusReason)
            for (const key of [Qt.Key_Down, Qt.Key_PageDown, Qt.Key_Up, Qt.Key_PageUp]) {
                keyClick(key)
                compare(page.contentY, 0)
            }
            // What is only read scrolls.
            field.readOnly = true
            keyClick(Qt.Key_PageDown)
            verify(page.contentY > 0)
            page.contentY = 0
        }
    }

    function test_a_key_s_step_scrolls_from_its_buttons() {
        const step = createTemporaryObject(stepComponent, testCase)
        waitForRendering(step)
        const page = findChild(step, "keyPage")
        step.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(page.contentY, Theme.space40)
        keyClick(Qt.Key_End)
        compare(page.contentY, page.contentHeight - page.height)
        verify(step.button.activeFocus)
    }

    function test_a_dialog_in_a_low_window_data(): var {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }
    function test_a_dialog_in_a_low_window(data: var) {
        Session.dark = data.dark
        const window = testCase.Window.window
        window.height = 260
        tryCompare(window.contentItem, "height", 260)
        const dialog = createTemporaryObject(dialogComponent, testCase)
        dialog.openFromKeyboard()
        tryCompare(dialog, "opened", true)
        const body = dialog.contentItem
        const page = body.view
        verify(page.contentHeight > page.height)
        verify(findChild(page, "pageScrollBar").lasting, "it shows that there is more")
        const cancel = findChild(body, "confirmCancel")
        verify(cancel.activeFocus)
        const seen = () => {
            const y = cancel.mapToItem(null, 0, 0).y
            return y >= 0 && y + cancel.height <= 260
        }
        verify(seen(), "the buttons stay")
        keyClick(Qt.Key_Down)
        compare(page.contentY, Theme.space40)
        keyClick(Qt.Key_End)
        compare(page.contentY, page.contentHeight - page.height)
        verify(seen() && cancel.activeFocus)
        keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
    }

    function test_a_dialog_with_room_stands_as_before() {
        const dialog = createTemporaryObject(dialogComponent, testCase, { message: "It can't be undone." })
        dialog.openFromKeyboard()
        tryCompare(dialog, "opened", true)
        const page = dialog.contentItem.view
        verify(Math.abs(page.contentHeight - page.height) < 1)
        const last = findChild(dialog.contentItem, "confirmMessage")
        const act = findChild(dialog.contentItem, "confirmAct")
        const gap = act.mapToItem(null, 0, 0).y - last.mapToItem(null, 0, last.height).y
        verify(Math.abs(gap - Theme.space20) < 1, gap)
        dialog.close()
    }
}
