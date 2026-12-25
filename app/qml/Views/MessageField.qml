import QtQuick
import QtQuick.Templates as T
import MyMail

// A few lines of plain text to go with an act (DESIGN §3.29, "Message (optional)"): it grows with what is written, up to a point.
// Tab goes on; Enter begins a new line.
T.TextArea {
    id: field

    required property string name

    implicitHeight: Math.max(Theme.messageFieldHeight, contentHeight + topPadding + bottomPadding)
    padding: Theme.space10
    selectByMouse: true
    textFormat: Text.PlainText
    wrapMode: TextEdit.Wrap
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textBase
    color: Theme.text
    selectionColor: Theme.selection
    selectedTextColor: Theme.text
    KeyNavigation.priority: KeyNavigation.BeforeItem

    // Tab is the way on, not a sign in the text.
    Keys.onTabPressed: nextItemInFocusChain(true).forceActiveFocus(Qt.TabFocusReason)
    Keys.onBacktabPressed: nextItemInFocusChain(false).forceActiveFocus(Qt.BacktabFocusReason)

    background: Rectangle {
        radius: Theme.radiusControl
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        FocusRing {
            shown: field.activeFocus
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: name
    Accessible.multiLine: true
}
