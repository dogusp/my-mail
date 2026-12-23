import QtQuick
import QtQuick.Templates as T
import MyMail

// A value that goes up and down in steps (DESIGN §3.9, "Text size"): minus, the value, plus, one Tab
// stop. Right and Up step up, Left and Down step down. It decides nothing: `stepped` says which way,
// and the owner says what the value is and whether it can go further.
T.Control {
    id: stepper

    required property string name
    // The value as it is drawn, and as the number a screen reader asks for by these names.
    required property string text
    required property real value
    required property real minimumValue
    required property real maximumValue
    required property real stepSize
    required property string lessText
    required property string moreText
    property bool canLess: true
    property bool canMore: true

    signal stepped(int step)

    function step(by: int) {
        if (enabled && (by > 0 ? canMore : canLess))
            stepped(by)
    }

    // Said when a press changed it; with the focus here the screen reader reads the new number itself.
    onTextChanged: if (!activeFocus && (less.hovered || more.hovered)) Accessible.announce(text)

    implicitWidth: implicitContentWidth
    implicitHeight: implicitContentHeight
    padding: 0
    focusPolicy: Qt.TabFocus

    component StepButton: IconButton {
        id: button

        focusPolicy: Qt.NoFocus

        Rectangle {
            anchors.fill: parent
            radius: Theme.radiusControl
            color: Theme.none
            border.width: Theme.borderWidth
            border.color: Theme.border
        }
    }

    contentItem: Row {
        spacing: Theme.space4

        StepButton {
            id: less

            objectName: "stepLess"
            iconName: "minus"
            text: stepper.lessText
            enabled: stepper.enabled && stepper.canLess
            onClicked: stepper.step(-1)
        }

        Label {
            objectName: "stepValue"
            anchors.verticalCenter: parent.verticalCenter
            width: Theme.stepperValueWidth
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Base
            font.features: { "tnum": 1 }
            text: stepper.text
            enabled: stepper.enabled
            Accessible.ignored: true
        }

        StepButton {
            id: more

            objectName: "stepMore"
            iconName: "plus"
            text: stepper.moreText
            enabled: stepper.enabled && stepper.canMore
            onClicked: stepper.step(1)
        }
    }

    background: Item {
        FocusRing {
            shown: stepper.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Right || event.key === Qt.Key_Up || event.key === Qt.Key_Plus)
            stepper.step(1)
        else if (event.key === Qt.Key_Left || event.key === Qt.Key_Down || event.key === Qt.Key_Minus)
            stepper.step(-1)
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.SpinBox
    Accessible.name: name
    Accessible.focusable: true
    Accessible.onIncreaseAction: stepper.step(1)
    Accessible.onDecreaseAction: stepper.step(-1)
}
