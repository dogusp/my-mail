import QtQuick
import MyMail

// What a conversation is, under its subject (DESIGN §3.25): how many messages, how many of them unread and
// between whom; at the far edge the other order. `text` and `orderText` are the core's.
Item {
    id: line

    property string text
    property string orderText

    signal orderRequested()

    readonly property bool stacked: order.visible && words.implicitWidth + Theme.space12 + order.width > width

    implicitHeight: order.visible ? (stacked ? words.height + order.height : Math.max(words.height, order.height))
                                  : words.height

    AnyScriptLabel {
        id: words

        objectName: "conversationText"
        y: line.stacked || !order.visible ? 0 : Math.round((parent.height - height) / 2)
        width: Math.max(0, parent.width - (order.visible && !line.stacked ? order.width + Theme.space12 : 0))
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Md
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: line.text
    }

    TextButton {
        id: order

        objectName: "conversationOrder"
        visible: text.length > 0
        // Its words end where the messages do.
        x: line.stacked ? -leftPadding : parent.width - width + rightPadding
        y: line.stacked ? words.height : Math.round((parent.height - height) / 2)
        small: true
        text: line.orderText
        onClicked: line.orderRequested()
    }
}
