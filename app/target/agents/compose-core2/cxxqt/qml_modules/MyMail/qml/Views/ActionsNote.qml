import QtQuick
import MyMail

// A line in a message's header that says what was done with it (DESIGN §3.13): "Back in Inbox
// tomorrow at 08:00" with Change and Unsnooze, "Flagged · due Friday 18 December" with Change and
// Clear flag. The buttons go under the words when the pane is too narrow for both.
Item {
    id: note

    property string iconName
    property color iconColor: Theme.textSoft
    property string text
    property string changeText: "Change"
    property string endText

    // `button` is what the panel that asks opens under.
    signal changeRequested(Item button, bool fromKeyboard)
    signal endRequested()

    readonly property bool stacked: words.x + words.implicitWidth + Theme.space8 + buttons.width > width

    implicitHeight: stacked ? words.height + buttons.height : Math.max(words.height, buttons.height)

    Icon {
        y: Math.round((Theme.controlSm - height) / 2)
        glyph: note.iconName
        size: Theme.iconRow
        color: note.iconColor
    }

    Label {
        id: words

        objectName: "noteText"
        x: Theme.iconRow + Theme.space6
        width: Math.min(implicitWidth, note.width - x)
        height: Math.max(Theme.controlSm, implicitHeight)
        verticalAlignment: Text.AlignVCenter
        textStyle: Label.Md
        tone: Label.Soft
        text: note.text
        wrapMode: Text.Wrap
    }

    Row {
        id: buttons

        x: note.stacked ? words.x - change.leftPadding : words.x + words.width + Theme.space8
        y: note.stacked ? words.height : 0

        TextButton {
            id: change

            objectName: "noteChange"
            small: true
            text: note.changeText
            Accessible.description: note.text
            onClicked: note.changeRequested(change, visualFocus)
        }

        TextButton {
            objectName: "noteEnd"
            small: true
            text: note.endText
            Accessible.description: note.text
            onClicked: note.endRequested()
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: text
}
