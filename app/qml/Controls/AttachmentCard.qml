import QtQuick
import MyMail

// A file that goes with the mail being written (DESIGN §3.2): its name, how large it is or what is
// wrong with it, and a button that takes it out. While it is uploaded a line shows how far it is; an
// upload that failed can be tried again.
Item {
    id: card

    required property int index
    required property string name
    required property string note
    required property string shortNote
    // "ready", "uploading", "failed" (try again) or "refused" (too large).
    required property string status
    required property real progress
    // Little room: the short words.
    property bool narrow: false

    readonly property bool wrong: status === "failed" || status === "refused"

    // The keyboard is on one of its buttons.
    readonly property bool inUse: retry.activeFocus || remove.activeFocus

    signal removeRequested()
    signal retryRequested()

    // The keyboard comes from a card that left, or from Send: a quick second press takes nothing out.
    function focusRemove(reason: int) {
        remove.takeKeys(reason)
    }

    implicitWidth: Theme.scaled(Theme.attachmentCardWidth)
    implicitHeight: Math.max(words.implicitHeight, buttons.implicitHeight) + 2 * Theme.space8

    Rectangle {
        anchors.fill: parent
        radius: Theme.radiusControl
        color: Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border
    }

    Icon {
        id: icon

        x: Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        glyph: card.wrong ? "error" : "file"
        size: Theme.iconLg
        color: card.wrong ? Theme.negative : Theme.muted
    }

    Column {
        id: words

        anchors.left: icon.right
        anchors.leftMargin: Theme.space10
        anchors.right: buttons.left
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter

        AnyScriptLabel {
            objectName: "fileName"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            text: card.name
            elide: Text.ElideMiddle
            Accessible.ignored: true
        }

        Label {
            objectName: "fileNote"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Sm
            tone: card.wrong ? Label.Negative : Label.Muted
            text: card.narrow ? card.shortNote : card.note
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
    }

    Row {
        id: buttons

        anchors.right: parent.right
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter

        IconButton {
            id: retry

            objectName: "fileRetry"
            visible: card.status === "failed"
            iconName: "retry"
            text: "Try again"
            onClicked: {
                // It goes when the upload starts.
                if (activeFocus)
                    card.focusRemove(focusReason)
                card.retryRequested()
            }
        }

        IconButton {
            id: remove

            objectName: "fileRemove"
            iconName: "window-close"
            iconSize: Theme.iconSm
            text: (card.status === "uploading" ? "Cancel the upload of " : "Remove ") + card.name
            onClicked: card.removeRequested()
        }
    }

    // Inside the outline, clipped by the card's round corners.
    ProgressBar {
        objectName: "fileProgress"
        visible: card.status === "uploading"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: Theme.borderWidth
        bottomLeftRadius: Theme.radiusControl - Theme.borderWidth
        bottomRightRadius: bottomLeftRadius
        value: card.progress
        name: "Uploading " + card.name
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: name + ", " + note
}
