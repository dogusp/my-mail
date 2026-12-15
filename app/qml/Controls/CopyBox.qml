import QtQuick
import MyMail

// The copy box (DESIGN §3.3 `copyBox`): `window` fill, 1 px `border`, radius 8, padding
// 10 10 10 14, gap 10; the text in `mono` 13 `textSoft`, and a compact secondary button on the
// right. The text is shown on one line, ellipsised in the middle, unless `wrapping` is set; then
// it wraps at line height 1.5 and the button sits under it. The button reports `copyRequested`
// (the core puts the text on the clipboard) and then reads "Copied" for `copiedFeedback`.
Rectangle {
    id: box

    property string text
    property string buttonText: "Copy"
    property bool wrapping: false
    // The accessible name of the button ("Copy the sign-in link"), when "Copy" alone is unclear.
    property string buttonName: buttonText
    readonly property bool showingCopied: copiedTimer.running
    readonly property alias button: copyButton

    signal copyRequested()

    implicitWidth: Theme.signInCardWidth
    implicitHeight: layout.implicitHeight + Theme.copyBoxPaddingTop + Theme.copyBoxPaddingBottom
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Timer {
        id: copiedTimer

        interval: Theme.copiedFeedback
    }

    Item {
        id: layout

        anchors.fill: parent
        anchors.topMargin: Theme.copyBoxPaddingTop
        anchors.rightMargin: Theme.copyBoxPaddingRight
        anchors.bottomMargin: Theme.copyBoxPaddingBottom
        anchors.leftMargin: Theme.copyBoxPaddingLeft
        implicitHeight: box.wrapping ? content.implicitHeight + Theme.space8 + copyButton.implicitHeight
                                     : Math.max(content.implicitHeight, copyButton.implicitHeight)

        Label {
            id: content

            objectName: "copyBoxText"
            anchors.left: parent.left
            anchors.right: box.wrapping ? parent.right : copyButton.left
            anchors.rightMargin: box.wrapping ? 0 : Theme.space10
            anchors.top: box.wrapping ? parent.top : undefined
            anchors.verticalCenter: box.wrapping ? undefined : parent.verticalCenter
            textStyle: Label.Mono
            tone: Label.Soft
            text: box.text
            wrapMode: box.wrapping ? Text.WrapAnywhere : Text.NoWrap
            elide: box.wrapping ? Text.ElideNone : Text.ElideMiddle
            lineHeight: box.wrapping ? Theme.monoWrapLine : Theme.monoLine
        }

        Button {
            id: copyButton

            objectName: "copyBoxButton"
            anchors.right: box.wrapping ? undefined : parent.right
            anchors.left: box.wrapping ? parent.left : undefined
            anchors.bottom: box.wrapping ? parent.bottom : undefined
            anchors.verticalCenter: box.wrapping ? undefined : parent.verticalCenter
            size: Button.Compact
            text: box.showingCopied ? "Copied" : box.buttonText
            Accessible.name: box.showingCopied ? "Copied" : box.buttonName
            onClicked: {
                box.copyRequested()
                copiedTimer.restart()
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: text
}
