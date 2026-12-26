import QtQuick
import MyMail

// A question or a hint above what it is about (DESIGN §3.2): `selectionInactive`, radius 6, an icon,
// 13 `textSoft` words and up to two buttons. It never covers anything and nothing waits for it.
Rectangle {
    id: bar

    property string iconName: "warning"
    property color iconColor: Theme.warning
    required property string message
    property string actionText
    property string otherText
    // The action as an outlined button, when it is the one thing to do here.
    property bool boxed: false
    // Its name for screen readers, when the word alone is unclear ("Turn off the automatic replies").
    property string actionName: actionText
    // The words lead somewhere: they are a link (Tab reaches it).
    property bool linked: false
    // A × at the end with this name ("Don't ask again").
    property string dismissText
    readonly property Item actionButton: boxed ? boxedAction : action

    // The action gets the keyboard where the user didn't go there: a quick second press does nothing.
    function takeKeys(reason: int) {
        if (boxed)
            boxedAction.takeKeys(reason)
        else
            action.takeKeys(reason)
    }

    // Beside the buttons the words would be a narrow column: the buttons go under them.
    readonly property real wordsLeft: icon.x + icon.width + Theme.space10
    readonly property real wordsBeside: width - wordsLeft - Theme.space10 - buttons.width - Theme.space4
    readonly property bool stacked: wordsBeside < Math.min(row.implicitWidth, Theme.noticeWordsLeast)

    signal acted()
    signal otherActed()
    signal linkActivated()
    signal dismissed()

    implicitHeight: stacked ? row.height + buttons.height + Theme.space6 + Theme.space8 + Theme.space4
                            : Math.max(row.height, Theme.control) + 2 * Theme.space4
    radius: Theme.radiusControl
    color: Theme.selectionInactive

    // Said when it comes, without taking the focus, once its words are this one's: they may follow a
    // moment after it shows. While it stands it is said again only with other words.
    onVisibleChanged: {
        if (visible)
            Qt.callLater(bar.sayNew)
        else
            said = ""
    }
    onMessageChanged: Qt.callLater(bar.sayNew)

    signal announced(string text)

    property string said

    function sayNew() {
        // It can come when the bar is going with its window: then it is not seen any more.
        if (visible && message !== said)
            say()
    }
    // Also with the same words: Send was pressed again.
    function say() {
        if (!visible || message.length === 0)
            return
        said = message
        Accessible.announce(message)
        announced(message)
    }

    Icon {
        id: icon

        x: Theme.space12
        y: bar.stacked ? row.y + Math.round((Theme.textMdLine - height) / 2) : Math.round((bar.height - height) / 2)
        glyph: bar.iconName
        color: bar.iconColor
    }

    Label {
        id: row

        objectName: "noticeText"
        x: bar.wordsLeft
        y: bar.stacked ? Theme.space8 : Math.round((bar.height - height) / 2)
        width: Math.max(0, bar.stacked ? bar.width - x - Theme.space12 : bar.wordsBeside)
        textStyle: Label.Md
        tone: Label.Soft
        text: bar.message
        wrapMode: Text.Wrap
        font.underline: bar.linked && (wordsHover.hovered || words.activeFocus)

        HoverHandler {
            id: wordsHover

            enabled: bar.linked
            cursorShape: Qt.PointingHandCursor
        }
        TapHandler {
            enabled: bar.linked
            onTapped: bar.linkActivated()
        }

        Item {
            id: words

            objectName: "noticeLink"
            visible: bar.linked
            anchors.fill: parent
            activeFocusOnTab: true
            Keys.onReturnPressed: bar.linkActivated()
            Keys.onEnterPressed: bar.linkActivated()
            Keys.onSpacePressed: bar.linkActivated()

            FocusRing {
                shown: words.activeFocus
            }

            Accessible.role: Accessible.Link
            Accessible.name: bar.message
            Accessible.focusable: true
            Accessible.onPressAction: bar.linkActivated()
        }
    }

    Row {
        id: buttons

        anchors.right: parent.right
        anchors.rightMargin: Theme.space4
        y: bar.stacked ? row.y + row.height + Theme.space6 : Math.round((bar.height - height) / 2)
        spacing: bar.boxed ? Theme.space4 : 0

        TextButton {
            id: action

            objectName: "noticeAction"
            visible: text.length > 0 && !bar.boxed
            text: bar.actionText
            Accessible.name: bar.actionName
            tone: TextButton.Soft
            onClicked: bar.acted()
        }

        Button {
            id: boxedAction

            objectName: "noticeBoxed"
            anchors.verticalCenter: parent.verticalCenter
            visible: text.length > 0 && bar.boxed
            size: Button.Compact
            text: bar.actionText
            Accessible.name: bar.actionName
            onClicked: bar.acted()
        }

        TextButton {
            objectName: "noticeOther"
            visible: text.length > 0
            text: bar.otherText
            tone: TextButton.Soft
            onClicked: bar.otherActed()
        }

        IconButton {
            objectName: "noticeDismiss"
            anchors.verticalCenter: parent.verticalCenter
            visible: text.length > 0
            implicitWidth: Theme.controlToastClose
            implicitHeight: Theme.controlToastClose
            iconName: "window-close"
            iconSize: Theme.iconDismiss
            text: bar.dismissText
            onClicked: bar.dismissed()
        }
    }

    Accessible.role: Accessible.StatusBar
    Accessible.name: message
}
