import QtQuick
import QtQuick.Templates as T
import MyMail

// A text button. `variant` is Button.Primary (accent fill: the one main action of a screen) or
// Button.Secondary (pane fill with a border). `Space` and `Enter` press it from the keyboard.
// A click acts without taking the focus (DESIGN §4.3): the keyboard stays where the user was.
// Disabled, it is drawn with tokens (DESIGN §2.1), skipped by Tab and reported disabled.
T.Button {
    id: control

    enum Variant {
        Primary,
        Secondary
    }

    property int variant: Button.Secondary

    readonly property bool primary: variant === Button.Primary
    // The overlay for the current state, drawn over the fill.
    readonly property color stateOverlay: !enabled ? Theme.none
                                        : down ? (primary ? Theme.accentPressOverlay : Theme.press)
                                        : hovered ? (primary ? Theme.accentHoverOverlay : Theme.hover)
                                        : Theme.none

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    leftPadding: Theme.space12
    rightPadding: Theme.space12
    topPadding: 0
    bottomPadding: 0
    focusPolicy: Qt.TabFocus
    // Qt 6 delivers hover to disabled controls too; a disabled button shows no hover state.
    hoverEnabled: enabled

    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd
    font.weight: Theme.weightMedium

    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font: control.font
        color: !control.enabled ? Theme.faint : control.primary ? Theme.accentOn : Theme.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    background: Rectangle {
        implicitWidth: Theme.control
        implicitHeight: Theme.control
        radius: Theme.radiusControl
        // Disabled: the primary drops its accent for `selectionInactive`, the secondary its fill.
        color: control.primary ? (control.enabled ? Theme.accent : Theme.selectionInactive)
                               : (control.enabled ? Theme.pane : Theme.none)
        border.width: control.primary ? 0 : Theme.borderWidth
        border.color: Theme.border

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

    Keys.onReturnPressed: (event) => { control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { control.animateClick(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
