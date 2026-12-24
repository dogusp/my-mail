import QtQuick
import QtQuick.Templates as T
import MyMail

// A check box (DESIGN §3.12): the 16 px box in a pointer target of `targetSize`, and its words
// beside it when `showText` is set; `text` is always its name. It decides nothing: a click, Space or
// Enter only reports `toggleRequested`, and whoever owns the state sets `value`.
T.AbstractButton {
    id: control

    property int value: CheckMark.Off
    property bool showText: false
    property int targetSize: Theme.control
    property bool onSelection: false
    property bool reversed: false

    signal toggleRequested()

    implicitWidth: showText ? targetSize + label.implicitWidth + Theme.space4 : targetSize
    implicitHeight: targetSize
    padding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        CheckMark {
            objectName: "checkMark"
            x: Math.round((control.targetSize - width) / 2)
            anchors.verticalCenter: parent.verticalCenter
            value: control.value
            enabled: control.enabled
            onSelection: control.onSelection
            reversed: control.reversed
        }

        Text {
            id: label

            visible: control.showText
            x: control.targetSize
            width: Math.min(implicitWidth, parent.width - x)
            anchors.verticalCenter: parent.verticalCenter
            text: control.text
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textBase
            color: control.enabled ? Theme.text : Theme.faint
            elide: Text.ElideRight
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: !control.enabled ? Theme.none
             : control.down ? Theme.press : control.hovered ? Theme.hover : Theme.none

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    onClicked: toggleRequested()
    Keys.onReturnPressed: (event) => { control.toggleRequested(); event.accepted = true }
    Keys.onEnterPressed: (event) => { control.toggleRequested(); event.accepted = true }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: control
        on: control.value === CheckMark.On
    }

    Accessible.role: Accessible.CheckBox
    Accessible.name: text
    Accessible.checkStateMixed: value === CheckMark.Some
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
    Accessible.onToggleAction: control.click()
}
