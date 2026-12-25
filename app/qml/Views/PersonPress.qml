import QtQuick
import QtQuick.Templates as T
import MyMail

// Lies over somebody's name and opens the small card (DESIGN §3.38) with a press or Enter. The name itself is drawn, and stays, below it.
T.AbstractButton {
    id: press

    // Who it is, for a screen reader.
    required property string who

    signal cardRequested(bool byKeyboard)

    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled
    onClicked: press.cardRequested(visualFocus)

    background: Item {
        Rectangle {
            objectName: "stateOverlay"
            anchors.fill: parent
            anchors.leftMargin: -Theme.space4
            anchors.rightMargin: -Theme.space4
            radius: Theme.radiusSmall
            color: press.down ? Theme.press : press.hovered ? Theme.hover : Theme.none
        }
        FocusRing {
            anchors.leftMargin: -Theme.space4
            anchors.rightMargin: -Theme.space4
            shown: press.visualFocus
            targetRadius: Theme.radiusSmall
        }
    }
    HoverHandler {
        cursorShape: Qt.PointingHandCursor
    }

    Keys.onReturnPressed: (event) => { press.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { press.animateClick(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: who
    Accessible.focusable: true
    Accessible.onPressAction: press.click()
}
