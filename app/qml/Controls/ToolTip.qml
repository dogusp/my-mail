import QtQuick
import QtQuick.Templates as T
import MyMail

// A short hint below its parent control: the action's name and its shortcut (DESIGN.md §5).
T.ToolTip {
    id: control

    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? parent.height + Theme.space4 : 0
    margins: Theme.space6
    topPadding: Theme.space4
    bottomPadding: Theme.space4
    leftPadding: Theme.space8
    rightPadding: Theme.space8
    delay: Theme.tooltipDelay
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent
                 | T.Popup.CloseOnReleaseOutsideParent

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    // The fade in and out: short, and kept short with reduced motion (DESIGN §2.8).
    readonly property int fadeDuration: Theme.fadeNormal
    // What the transitions below actually use (read by the tests).
    readonly property int enterDuration: fadeIn.duration
    readonly property int exitDuration: fadeOut.duration

    font.family: Theme.fontFamily
    font.pixelSize: Theme.textSm

    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        lineHeightMode: Text.FixedHeight
        lineHeight: Theme.textSmLine
        color: Theme.text
        wrapMode: Text.Wrap
    }

    background: Rectangle {
        color: Theme.raised
        radius: Theme.radiusControl
        border.width: Theme.floatingFrame
        border.color: Theme.borderStrong
    }

    enter: Transition {
        NumberAnimation {
            id: fadeIn

            property: "opacity"
            from: 0
            to: 1
            duration: control.fadeDuration
            easing.type: Theme.easeIn
        }
    }
    exit: Transition {
        NumberAnimation {
            id: fadeOut

            property: "opacity"
            from: 1
            to: 0
            duration: control.fadeDuration
            easing.type: Theme.easeOut
        }
    }
}
