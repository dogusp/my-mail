import QtQuick
import QtQuick.Templates as T
import MyMail

// A button that shows a value and opens its choices: 32 tall, 14/400 `text` and a chevron at the far
// edge, outlined in Settings and `flat` (no outline, 13 `textSoft`) in the writing window. `label`
// comes before the value in the lighter ink ("Signature **Work**").
T.Button {
    id: control

    property string label
    property bool open: false
    // 13 px words, among other small ones (Settings).
    property bool small: false
    // It can't be opened for now, and `problem` says why. It keeps the keyboard, which would be nowhere if it went off while it has it.
    property bool resting: false
    // What it opens: choices, or a month ("calendar").
    property string glyph: "chevron-down"
    // What is chosen cannot be: the outline says so, and `problem` for screen readers.
    property bool invalid: false
    property string problem
    property string spokenName: label.length > 0 ? label + ": " + text : text

    readonly property color inkColor: !enabled || resting ? Theme.faint
                                    : !flat || hovered || visualFocus || open ? Theme.text : Theme.textSoft

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Theme.control
    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: 0
    bottomPadding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled && !resting

    contentItem: Item {
        implicitWidth: labelText.width + Math.ceil(valueText.implicitWidth) + Theme.space8 + chevron.width

        Text {
            id: labelText

            anchors.verticalCenter: parent.verticalCenter
            width: text.length > 0 ? Math.ceil(implicitWidth) + Theme.space6 : 0
            text: control.label
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textMd
            color: control.enabled && !control.resting ? Theme.muted : Theme.faint
        }

        Text {
            id: valueText

            objectName: "selectedValue"
            anchors.left: labelText.right
            anchors.right: chevron.left
            anchors.rightMargin: Theme.space8
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            text: control.text
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: control.flat || control.small ? Theme.textMd : Theme.textBase
            font.weight: control.flat ? Theme.weightMedium : Theme.weightRegular
            color: control.inkColor
            elide: Text.ElideRight
        }

        Icon {
            id: chevron

            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.glyph
            size: control.glyph === "chevron-down" ? Theme.iconSm : Theme.iconRow
            color: control.enabled && !control.resting ? Theme.muted : Theme.faint
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: !control.enabled || control.resting ? Theme.none : control.down || control.open ? Theme.press
             : control.hovered ? Theme.hover : Theme.none
        border.width: control.flat ? 0 : Theme.borderWidth
        border.color: control.invalid ? Theme.negative : Theme.border

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    Keys.onPressed: (event) => {
        if (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Down)
            return
        event.accepted = true
        control.click()
    }

    Accessible.role: Accessible.ButtonMenu
    Accessible.name: spokenName
    Accessible.description: problem
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
