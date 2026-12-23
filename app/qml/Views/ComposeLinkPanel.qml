import QtQuick
import MyMail

// A new link, or the one the cursor is in (DESIGN §3.2): its words and its address. The selected words
// and a web address on the clipboard are filled in. Enter puts it in, Esc changes nothing. A link that is
// left without an address is none any more: that is how the keyboard removes one.
PickerPopup {
    id: panel

    property RichTextArea area: null
    property int start: 0
    property int end: 0
    property bool changing: false
    property bool refused: false
    readonly property bool removing: changing && address.text.trim().length === 0

    // Under `button` for a new link, at the text for one that is there.
    function openFor(target: RichTextArea, button: Item) {
        area = target
        const link = target.linkRange
        changing = link.length > 0
        start = changing ? link[0] : target.selectionStart
        end = changing ? link[1] : target.selectionEnd
        words.text = target.getText(start, end).replace(/[\u2028\u2029]/g, " ")
        address.text = changing ? target.link : Editor.offeredLink()
        refused = false
        if (button && button.visible && !changing) {
            parent = button
            x = 0
            y = button.height + Theme.space4
        } else {
            const cursor = target.positionToRectangle(start)
            parent = target
            x = Math.round(Math.min(cursor.x, target.width - width))
            y = Math.round(cursor.y + cursor.height + Theme.space6)
        }
        openedFromKeyboard = true
        remember(target.Window.window)
        open()
    }

    function insert() {
        if (removing) {
            Editor.removeLink(area.textDocument, start)
            area.refresh()
            close()
            return
        }
        if (!Editor.setLink(area.textDocument, start, end, words.text, address.text)) {
            refused = true
            address.input.forceActiveFocus(Qt.TabFocusReason)
            // The keyboard was there already, so nothing else says it.
            address.input.Accessible.announce(address.problem, Accessible.Assertive)
            return
        }
        area.refresh()
        close()
    }

    width: Theme.linkPanelWidth
    padding: Theme.space14
    initialFocusItem: words.text.length > 0 ? address.input : words.input
    name: changing ? "Edit the link" : "Insert a link"

    contentItem: Column {
        spacing: Theme.space12

        TextField {
            id: words

            objectName: "linkWords"
            width: parent.width
            label: "Text"
            onAccepted: address.input.forceActiveFocus(Qt.TabFocusReason)
        }

        TextField {
            id: address

            objectName: "linkTarget"
            width: parent.width
            label: "Address"
            problem: panel.refused ? "This isn't an address a link can have" : ""
            onTextChanged: panel.refused = false
            onAccepted: panel.insert()
        }

        Row {
            anchors.right: parent.right
            spacing: Theme.space8

            Button {
                objectName: "linkCancel"
                size: Button.Small
                text: "Cancel"
                onClicked: panel.close()
            }
            Button {
                objectName: "linkInsert"
                size: Button.Small
                variant: Button.Primary
                text: panel.removing ? "Remove link" : panel.changing ? "Change link" : "Insert link"
                onClicked: panel.insert()
            }
        }
    }
}
