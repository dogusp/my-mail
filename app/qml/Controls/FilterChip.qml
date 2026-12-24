import QtQuick
import QtQuick.Templates as T
import MyMail

// A search filter (DESIGN §3.16): a 26 px pill, 12/500 `muted` in a 1 px `border`, with a chevron when
// it opens choices. Set, it shows its value on `selection` with an `accent` outline and a × in its circle: a click
// anywhere on it, Enter, Space, Delete or Backspace clears it. It decides nothing: it reports `clicked`
// or `cleared`, and whoever owns the state changes `text` and `active`.
T.AbstractButton {
    id: chip

    // It has a value.
    property bool active: false
    // It opens a menu while it has none.
    property bool opens: false
    // Its menu is open.
    property bool open: false

    signal cleared()

    readonly property color inkColor: !enabled ? Theme.faint : active ? Theme.text : Theme.muted

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Theme.controlSm
    leftPadding: Theme.space10 + Theme.borderWidth
    rightPadding: active ? Math.round((height - Theme.controlXs) / 2) : Theme.space10 + Theme.borderWidth
    topPadding: 0
    bottomPadding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        implicitWidth: Math.ceil(label.implicitWidth) + (glyph.visible ? glyph.width + Theme.agendaMarkGap : 0)

        Text {
            id: label

            objectName: "chipText"
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(Math.ceil(implicitWidth),
                            parent.width - (glyph.visible ? glyph.width + Theme.agendaMarkGap : 0))
            horizontalAlignment: Text.AlignLeft
            text: chip.text
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textSm
            font.weight: Theme.weightMedium
            color: chip.inkColor
            elide: Text.ElideRight
        }

        // The × in its circle, or the chevron. The whole chip is what is pressed.
        Rectangle {
            id: glyph

            objectName: "chipMark"
            visible: chip.active || chip.opens
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            width: chip.active ? Theme.controlXs : Theme.iconChip
            height: width
            radius: height / 2
            color: !chip.active || !chip.enabled ? Theme.none
                 : chip.down ? Theme.titleButtonPress : chip.hovered ? Theme.titleButtonHover : Theme.titleButton

            Icon {
                objectName: "chipGlyph"
                anchors.centerIn: parent
                glyph: chip.active ? "window-close" : chip.opens ? "chevron-down" : ""
                size: chip.active ? Theme.iconRemove : Theme.iconChip
                color: chip.inkColor
            }
        }
    }

    background: Rectangle {
        radius: height / 2
        color: !chip.active ? Theme.none : chip.enabled ? Theme.selection : Theme.selectionInactive
        border.width: chip.active && !chip.enabled ? 0 : Theme.borderWidth
        border.color: chip.active ? Theme.accent : Theme.border

        Rectangle {
            objectName: "chipOverlay"
            anchors.fill: parent
            radius: parent.radius
            color: !chip.enabled ? Theme.none
                 : chip.down || chip.open ? Theme.press
                 : chip.hovered && !chip.active ? Theme.hover : Theme.none
        }

        FocusRing {
            shown: chip.visualFocus
            targetRadius: parent.radius
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
            chip.click()
        else if (event.key === Qt.Key_Down && chip.opens && !chip.active)
            chip.click()
        else if ((event.key === Qt.Key_Delete || event.key === Qt.Key_Backspace) && chip.active)
            chip.cleared()
        else
            return
        event.accepted = true
    }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: chip
        checkable: chip.active || !chip.opens
        on: chip.active
    }

    Accessible.role: opens && !active ? Accessible.ButtonMenu : Accessible.CheckBox
    Accessible.name: text
    Accessible.description: active ? "Press to clear" : ""
    Accessible.focusable: true
    Accessible.onPressAction: chip.click()
}
