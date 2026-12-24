import QtQuick
import QtQuick.Templates as T
import MyMail

// A long plain text to read (DESIGN §3.21): `mono`, in a frame, scrolled with the pointer or the keys. It
// can be selected and copied, and nothing in it is markup or a link.
Rectangle {
    id: box

    property alias text: area.text
    property alias textName: area.objectName
    property alias area: area
    // What screen readers call it.
    required property string name

    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Flickable {
        id: flick

        anchors.fill: parent
        anchors.margins: Theme.borderWidth
        contentWidth: width
        contentHeight: area.implicitHeight
        boundsBehavior: Flickable.StopAtBounds
        acceptedButtons: Qt.NoButton
        clip: true

        T.ScrollBar.vertical: ScrollBar {}

        T.TextArea {
            id: area

            width: flick.width
            height: Math.max(flick.height, implicitHeight)
            implicitHeight: contentHeight + topPadding + bottomPadding
            topPadding: Theme.space14
            bottomPadding: Theme.space14
            leftPadding: Theme.space16
            rightPadding: Theme.space16
            readOnly: true
            selectByMouse: true
            textFormat: Text.PlainText
            wrapMode: TextEdit.Wrap
            font.family: Theme.monoFontFamily
            font.pixelSize: Theme.note
            color: Theme.textSoft
            selectionColor: Theme.textMarked
            selectedTextColor: Theme.textMarkedOn
            onTextChanged: flick.contentY = 0

            // Read only: the keys scroll, and Tab goes on.
            Keys.onPressed: (event) => {
                const line = Theme.shortcutRowHeight
                const step = event.key === Qt.Key_Down ? line : event.key === Qt.Key_Up ? -line
                           : event.key === Qt.Key_PageDown || event.key === Qt.Key_Space ? flick.height - line
                           : event.key === Qt.Key_PageUp ? line - flick.height
                           : event.key === Qt.Key_Home ? -flick.contentHeight
                           : event.key === Qt.Key_End ? flick.contentHeight : 0
                if (step === 0 || event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier))
                    return
                flick.contentY = Math.max(0, Math.min(flick.contentHeight - flick.height, flick.contentY + step))
                event.accepted = true
            }

            background: Item {
                FocusRing {
                    shown: area.activeFocus
                    inside: true
                    targetRadius: Theme.radiusCard
                }
            }

            Accessible.role: Accessible.EditableText
            Accessible.readOnly: true
            Accessible.name: box.name
        }
    }
}
