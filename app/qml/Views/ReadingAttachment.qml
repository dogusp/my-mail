import QtQuick
import QtQuick.Templates as T
import MyMail

// An attached file of a message or of an event (DESIGN §3.1, §3.28): its name and size, and Save. Pressing the card asks for the file
// to be opened with the desktop's program for it; a program is only ever saved, with its button. While it is
// fetched a line shows how far it is; when that failed the button tries again.
T.Button {
    id: card

    required property string name
    required property string note
    required property string status
    required property real progress

    readonly property bool program: status === "program"
    readonly property bool failed: status === "failed"
    // A link to a file in the cloud: it opens in the browser, and there is nothing to save.
    readonly property bool link: status === "link"
    // It is only named: it can be had nowhere from here.
    readonly property bool elsewhere: status === "elsewhere"
    readonly property bool still: program || elsewhere

    signal openRequested()
    signal saveRequested()
    signal retryRequested()

    implicitWidth: Theme.scaled(Theme.attachmentCardWidth)
    implicitHeight: Math.max(words.implicitHeight, actionButton.implicitHeight) + topPadding + bottomPadding
    leftPadding: Theme.space12
    rightPadding: Theme.space8
    topPadding: Theme.space8
    bottomPadding: Theme.space8
    focusPolicy: still ? Qt.NoFocus : Qt.TabFocus
    hoverEnabled: enabled

    onClicked: {
        if (failed)
            retryRequested()
        else if (!still)
            openRequested()
    }

    contentItem: Item {
        Icon {
            id: icon

            anchors.verticalCenter: parent.verticalCenter
            glyph: "file"
            size: Theme.iconLg
        }

        Column {
            id: words

            anchors.left: icon.right
            anchors.leftMargin: Theme.space10
            anchors.right: actionButton.visible ? actionButton.left : parent.right
            anchors.rightMargin: !actionButton.visible ? Theme.space4 : Theme.space10
            anchors.verticalCenter: parent.verticalCenter

            AnyScriptLabel {
                objectName: "attachmentName"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                text: card.name
                // The end of a file's name says what it is.
                elide: Text.ElideMiddle
            }

            Label {
                objectName: "attachmentNote"
                visible: text.length > 0
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: card.failed ? Label.Negative : Label.Muted
                text: card.note
                wrapMode: Text.Wrap
            }
        }

        IconButton {
            id: actionButton

            objectName: "attachmentAction"
            visible: !card.link && !card.elsewhere
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            iconName: card.failed ? "retry" : "save"
            text: card.failed ? "Try again" : "Save " + card.name
            onClicked: {
                if (card.failed)
                    card.retryRequested()
                else
                    card.saveRequested()
            }
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: card.still ? Theme.none
             : card.down ? Theme.press : card.hovered ? Theme.hover : Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border

        // Clipped by the card's round corners.
        Item {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: Theme.borderWidth
            height: Theme.progressHeight
            clip: true

            ProgressBar {
                objectName: "attachmentProgress"
                visible: card.status === "downloading"
                anchors.fill: parent
                bottomLeftRadius: Theme.radiusControl - Theme.borderWidth
                bottomRightRadius: bottomLeftRadius
                value: card.progress
                name: "Downloading " + card.name
            }
        }

        FocusRing {
            shown: card.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    ToolTip {
        id: toolTip

        objectName: "attachmentToolTip"
        text: "my-mail doesn't open programs. Save it if you trust it."
        visible: card.program && card.hovered && !actionButton.hovered
    }

    Keys.onReturnPressed: (event) => { card.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { card.animateClick(); event.accepted = true }

    Accessible.role: still ? Accessible.Grouping : Accessible.Button
    Accessible.name: note.length > 0 ? name + ", " + note : name
    Accessible.description: program ? toolTip.text : elsewhere ? "" : failed ? "Try again" : "Open"
    Accessible.focusable: !still
    Accessible.onPressAction: card.click()
}
