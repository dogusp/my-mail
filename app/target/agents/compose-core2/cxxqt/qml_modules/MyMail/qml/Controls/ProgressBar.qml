import QtQuick
import MyMail

// How far something has come (DESIGN §2.12 `progressHeight`): a 3 px line, `accent` on
// `selectionInactive`. `value` is 0 to 1; `name` says what it is of.
Rectangle {
    id: bar

    required property real value
    required property string name
    readonly property real part: Math.max(0, Math.min(1, value))

    implicitHeight: Theme.progressHeight
    color: Theme.selectionInactive

    Rectangle {
        objectName: "progressFill"
        width: Math.round(bar.width * bar.part)
        height: parent.height
        color: Theme.accent
    }

    Accessible.role: Accessible.ProgressBar
    Accessible.name: name + ", " + Math.round(part * 100) + "%"
}
