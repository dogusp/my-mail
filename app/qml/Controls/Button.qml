import QtQuick
import QtQuick.Templates as T
import MyMail

// A text button. `variant` is Button.Primary (`accentFill`: the one main action of a screen),
// Button.Secondary (a 1 px outline on whatever is behind it) or Button.Link (only `accent` words, for the lesser of several, as high as
// those beside it). `size` is Button.Regular (36, the
// default), Button.Large (44, first start), Button.Small (32, an account row) or Button.Compact
// (30, inside a copy box). `Space` and `Enter` press it from the keyboard.
// A click acts without taking the focus (DESIGN §4.3): the keyboard stays where the user was.
// Disabled, it is drawn with tokens (DESIGN §2.1), skipped by Tab and reported disabled.
T.Button {
    id: control

    enum Variant {
        Primary,
        Secondary,
        Link
    }

    enum Size {
        Regular,
        Large,
        Small,
        Compact
    }

    property int variant: Button.Secondary
    property int size: Button.Regular
    // A 16 px icon before the words ("New mail"); empty for none.
    property string iconName
    // What it does cannot be undone: a secondary button with `negative` words (DESIGN §3.12).
    property bool destructive: false
    // The action's keys, for screen readers; empty when it has none.
    property string shortcut

    readonly property bool primary: variant === Button.Primary
    // On a selected row, which is filled with `accentFill`, a primary button is the other way round.
    property bool onSelection: false
    // A primary button has fills of its own under the pointer and while pressed (DESIGN §2.1).
    readonly property color fill: !enabled ? (primary ? Theme.selectionInactive : Theme.none)
                                : !primary ? Theme.none
                                : onSelection ? Theme.accentOn
                                : down ? Theme.accentFillPress
                                : hovered ? Theme.accentFillHover : Theme.accentFill
    // The overlay for the current state, drawn over the fill.
    readonly property color stateOverlay: !enabled ? Theme.none
                                        : primary ? Theme.none
                                        : down ? Theme.press
                                        : hovered ? Theme.hover
                                        : Theme.none

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    readonly property int sizeHeight: {
        switch (size) {
        case Button.Large: return Theme.controlXl
        case Button.Small: return Theme.buttonSmallHeight
        case Button.Compact: return Theme.buttonCompactHeight
        default: return Theme.controlLg
        }
    }
    readonly property int sizePadding: {
        switch (size) {
        case Button.Small: return Theme.buttonSmallPadding
        case Button.Compact: return Theme.buttonCompactPadding
        default: return Theme.buttonPadding
        }
    }

    leftPadding: sizePadding
    rightPadding: sizePadding
    topPadding: 0
    bottomPadding: 0
    focusPolicy: Qt.TabFocus
    // Qt 6 delivers hover to disabled controls too; a disabled button shows no hover state.
    hoverEnabled: enabled

    font.family: Theme.fontFamily
    font.pixelSize: {
        switch (size) {
        case Button.Large: return Theme.textLg
        case Button.Small: return Theme.buttonSmallFont
        case Button.Compact: return Theme.buttonCompactFont
        default: return Theme.textBase
        }
    }
    font.weight: primary ? Theme.weightSemiBold
               : size === Button.Small ? Theme.buttonSmallWeight
               : size === Button.Compact ? Theme.buttonCompactWeight
               : Theme.weightMedium

    readonly property color inkColor: !enabled ? Theme.faint : primary ? (onSelection ? Theme.accentFill : Theme.accentOn)
                                    : destructive ? (hovered || down ? Theme.negativeHover : Theme.negative)
                                    : variant === Button.Link ? (hovered || down ? Theme.accentHover : Theme.accent) : Theme.text

    contentItem: Text {
        id: label

        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: control.inkColor
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        // The icon and the words are centred together.
        leftPadding: icon.visible ? icon.width + (text.length > 0 ? Theme.space8 : 0) : 0

        Icon {
            id: icon

            objectName: "icon"
            anchors.verticalCenter: parent.verticalCenter
            x: Math.round((label.width + label.leftPadding - label.contentWidth) / 2) - label.leftPadding
            glyph: control.iconName
            color: control.inkColor
        }
    }

    background: Rectangle {
        implicitWidth: control.sizeHeight
        implicitHeight: control.sizeHeight
        radius: Theme.radiusControl
        color: control.fill
        // Disabled, the primary drops its accent for `selectionInactive` and has no outline; the
        // secondary keeps its outline.
        border.width: control.variant === Button.Secondary ? Theme.borderWidth : 0
        border.color: Theme.border

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        Rectangle {
            objectName: "stateOverlay"
            anchors.fill: parent
            radius: parent.radius
            color: control.stateOverlay

            Behavior on color {
                ColorAnimation { duration: Theme.durationFast }
            }
        }

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    // While a key is held it presses once. A press that is still shown is not begun again: its click would wait for the last of them.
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
