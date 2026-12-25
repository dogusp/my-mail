import QtQuick
import QtQuick.Templates as T
import MyMail

// A text button (DESIGN §3.3 `tx`): 32 tall, no fill or outline, 14/500 text in `accent`. Under
// the pointer it gets the `hover` overlay and its text turns `accentHover`. `tone` gives the
// muted (Back) or soft (Details) look stands on a chosen row (`accentOn`) or removes something for good (`negative`), `strong` the 600 weight of a toast's action, and
// `iconName` a leading glyph (a 14 px chevron for Back, 12 px for Details). A click acts without
// taking the focus (DESIGN §4.3).
T.Button {
    id: control

    enum Tone {
        Accent,
        Muted,
        Soft,
        AccentOn,
        Negative
    }

    property int tone: TextButton.Accent
    property bool strong: false
    // 26 tall with 13 px words, inside a line of text ("Change", "Clear").
    property bool small: false
    property string iconName
    property int iconSize: Theme.icon
    // The icon stands after the words ("Open", in the browser).
    property bool iconLast: false
    // The keyboard shortcut, when the action has one; it is part of the accessible description.
    property string shortcut

    readonly property color toneColor: !enabled ? Theme.faint
                                     : tone === TextButton.Muted ? Theme.muted
                                     : tone === TextButton.Soft ? Theme.textSoft
                                     : tone === TextButton.AccentOn ? Theme.accentOn
                                     : tone === TextButton.Negative ? (hovered || down ? Theme.negativeHover : Theme.negative)
                                     : hovered || down ? Theme.accentHover
                                     : Theme.accent

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    leftPadding: Theme.textButtonPadding
    rightPadding: Theme.textButtonPadding
    topPadding: 0
    bottomPadding: 0
    spacing: Theme.space4
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    font.family: Theme.fontFamily
    font.pixelSize: small ? Theme.textMd : Theme.textBase
    font.weight: strong ? Theme.weightSemiBold : Theme.weightMedium

    contentItem: Row {
        spacing: control.spacing
        layoutDirection: control.iconLast ? Qt.RightToLeft : Qt.LeftToRight

        Icon {
            objectName: "icon"
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.iconName
            size: control.iconSize
            color: control.toneColor
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            text: control.text
            textFormat: Text.PlainText
            font: control.font
            color: control.toneColor

            Behavior on color {
                ColorAnimation { duration: Theme.durationFast }
            }
        }
    }

    background: Rectangle {
        implicitWidth: Theme.control
        implicitHeight: control.small ? Theme.controlSm : Theme.control
        radius: Theme.radiusControl
        color: !control.enabled ? Theme.none
             : control.down ? Theme.press : control.hovered ? Theme.hover : Theme.none

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    // As in Button: while a key is held it presses once.
    Keys.onReturnPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onSpacePressed: (event) => { event.accepted = hold.repeats(event) }
    Keys.onReleased: (event) => { event.accepted = event.isAutoRepeat && event.key === Qt.Key_Space }

    readonly property KeyHold hold: KeyHold {}

    // Gives it the keyboard where the user didn't go there and it sends, deletes, answers or confirms: the second press of a quick pair
    // does nothing (DESIGN §4.3).
    function takeKeys(reason: int) {
        hold.rest()
        forceActiveFocus(reason)
    }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.description: shortcut.length > 0 ? "Shortcut: " + Session.shownKeys(shortcut) : ""
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
