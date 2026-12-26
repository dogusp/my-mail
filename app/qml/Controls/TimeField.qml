import QtQuick
import QtQuick.Templates as T
import MyMail

// A time that can be typed (DESIGN §3.13): 62 × 32, `window` fill, 13 px. It says every change with
// `typed`; the core reads it ("8", "0800" and "8:00" are one time) and `value` is that time as the
// system writes it, put in the field once it is left or accepted.
T.TextField {
    id: field

    property string value
    property bool invalid: false
    property string problem

    signal typed(string text)

    // While it is being typed the words are the user's; only then does another value wait.
    onValueChanged: if (!activeFocus) text = value
    onActiveFocusChanged: if (!activeFocus && !invalid && !fieldMenu.taken) text = value
    onInvalidChanged: if (!invalid && !activeFocus) text = value
    Component.onCompleted: text = value
    onTextEdited: typed(text)
    // What is wrong with it is said where it is typed, once for as long as it stays the same.
    onProblemChanged: if (problem.length > 0 && activeFocus) Accessible.announce(problem)

    implicitWidth: Math.max(Theme.timeFieldWidth, widest.advanceWidth + leftPadding + rightPadding)
    implicitHeight: Theme.control
    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: 0
    bottomPadding: 0
    verticalAlignment: TextInput.AlignVCenter
    selectByMouse: true
    maximumLength: 12
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd
    color: enabled ? Theme.text : Theme.faint
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn

    // A 12-hour clock needs more room ("12:30 PM").
    TextMetrics {
        id: widest

        font: field.font
        text: field.value
    }

    FieldMenu {
        id: fieldMenu

        target: field
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: field.enabled ? Theme.window : Theme.none
        border.width: Theme.borderWidth
        border.color: field.invalid ? Theme.negative : Theme.border

        FocusRing {
            shown: field.activeFocus
            targetRadius: Theme.radiusControl
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: "Time"
    Accessible.description: problem
}
