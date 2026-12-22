import QtQuick
import MyMail

// A reply being written in the reading pane, above the mail it answers (DESIGN §3.2): the writing
// view on a card. It is as tall as its text, up to `maximumHeight`, and scrolls inside after that.
FocusScope {
    id: card

    required property ComposeParts parts
    property real maximumHeight: Infinity
    readonly property alias view: inner

    signal signaturesRequested()

    implicitHeight: Math.min(maximumHeight, Math.ceil(inner.naturalHeight) + 2 * Theme.borderWidth)

    Rectangle {
        anchors.fill: parent
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.borderStrong
    }

    ComposeView {
        id: inner

        anchors.fill: parent
        anchors.margins: Theme.borderWidth
        focus: true
        inline: true
        parts: card.parts
        onSignaturesRequested: card.signaturesRequested()
    }
}
