import QtQuick
import QtQuick.Templates as T
import MyMail

// The read messages in the middle of a long conversation, folded into one line (DESIGN §3.25): "Show 29 more
// messages, 24 November to 13 December", dashed because something is left out here.
T.Button {
    id: more

    signal unfoldRequested()

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Math.max(Theme.conversationMoreHeight, implicitContentHeight + 2 * Theme.space8)
    leftPadding: Theme.space12
    rightPadding: Theme.space12
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        implicitWidth: words.implicitWidth + chevron.width + Theme.space8
        implicitHeight: words.implicitHeight

        Icon {
            id: chevron

            x: words.x + (words.width - words.contentWidth) / 2 - width - Theme.space8
            anchors.verticalCenter: parent.verticalCenter
            glyph: "chevron-down"
            size: Theme.iconSm
            color: Theme.muted
        }

        Label {
            id: words

            objectName: "moreText"
            x: chevron.width + Theme.space8
            width: parent.width - x
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            weight: Theme.weightMedium
            tone: more.hovered || more.visualFocus ? Label.Normal : Label.Soft
            text: more.text
            Accessible.ignored: true
        }
    }

    background: Rectangle {
        radius: Theme.radiusCard
        color: more.down ? Theme.press : more.hovered ? Theme.hover : Theme.none

        DashedFrame {
            anchors.fill: parent
            line: Theme.borderWidth
            dash: Theme.foldedRowDash
        }

        FocusRing {
            shown: more.visualFocus
            targetRadius: Theme.radiusCard
        }
    }

    onClicked: unfoldRequested()
    Keys.onReturnPressed: (event) => { more.unfoldRequested(); event.accepted = true }
    Keys.onEnterPressed: (event) => { more.unfoldRequested(); event.accepted = true }
    Keys.onRightPressed: (event) => { more.unfoldRequested(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.focusable: true
    Accessible.onPressAction: more.click()
}
