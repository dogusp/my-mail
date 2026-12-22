import QtQuick
import QtQuick.Templates as T
import MyMail

// A field whose value is chosen from a list that opens elsewhere (DESIGN §3.13, "Inside"): 36 tall,
// `window` fill, 1 px `border`, radius 6, an icon, the value and a chevron, with its label above it
// as a TextField has. A click, Space, Enter or Down asks for the list.
FocusScope {
    id: field

    property string label
    property string value
    property string iconName

    signal openRequested()

    implicitWidth: Theme.pickerWidth
    implicitHeight: heading.height + Theme.space6 + button.height

    Label {
        id: heading

        width: parent.width
        textStyle: Label.Sm
        tone: Label.Muted
        text: field.label
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    T.AbstractButton {
        id: button

        objectName: "selectButton"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Theme.controlLg
        focus: true
        focusPolicy: Qt.TabFocus
        hoverEnabled: enabled
        onClicked: field.openRequested()

        contentItem: Item {
            Icon {
                id: icon

                x: Theme.space10 + Theme.borderWidth
                anchors.verticalCenter: parent.verticalCenter
                glyph: field.iconName
                color: button.enabled ? Theme.muted : Theme.faint
            }

            Text {
                objectName: "selectValue"
                anchors.left: parent.left
                anchors.leftMargin: icon.x + (icon.visible ? icon.width + Theme.space8 : 0)
                anchors.right: chevron.left
                anchors.rightMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignLeft
                text: field.value
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textBase
                color: button.enabled ? Theme.text : Theme.faint
                elide: Text.ElideRight
            }

            Icon {
                id: chevron

                anchors.right: parent.right
                anchors.rightMargin: Theme.space10 + Theme.borderWidth
                anchors.verticalCenter: parent.verticalCenter
                glyph: "chevron-down"
                size: Theme.iconSm
                color: button.enabled ? Theme.muted : Theme.faint
            }
        }

        background: Rectangle {
            radius: Theme.radiusControl
            color: button.enabled ? Theme.window : Theme.none
            border.width: Theme.borderWidth
            border.color: Theme.border

            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: button.down ? Theme.press : button.hovered ? Theme.hover : Theme.none
            }

            FocusRing {
                shown: button.visualFocus
                targetRadius: Theme.radiusControl
            }
        }

        Keys.onPressed: (event) => {
            if (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter && event.key !== Qt.Key_Down)
                return
            event.accepted = true
            field.openRequested()
        }

        Accessible.role: Accessible.ComboBox
        Accessible.name: field.label
        Accessible.description: field.value
        Accessible.focusable: true
        Accessible.onPressAction: button.click()
    }
}
