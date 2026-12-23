import QtQuick
import QtQuick.Templates as T
import MyMail

// A one-line text field (DESIGN §3.3): 36 tall, `window` fill, 1 px `border` (the focus ring
// around it while it has the focus), radius 6, padding 0 10, 14 `text` or, with `mono`,
// 13 `mono`. `label` is shown above it (12 `muted`, 4 px gap) and is its accessible name;
// `problem` is shown under it in 12 `negative` and marks the field invalid. Plain text only.
FocusScope {
    id: field

    property string label
    property string placeholder
    property string problem
    property bool mono: false
    property alias text: input.text
    readonly property alias input: input
    readonly property bool invalid: problem.length > 0

    signal accepted()

    implicitWidth: Theme.signInCardWidth / 2
    implicitHeight: column.implicitHeight

    Column {
        id: column

        anchors.left: parent.left
        anchors.right: parent.right
        spacing: Theme.space4

        Label {
            objectName: "fieldLabel"
            width: parent.width
            visible: field.label.length > 0
            textStyle: Label.Sm
            tone: Label.Muted
            text: field.label
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        T.TextField {
            id: input

            objectName: "fieldInput"
            width: parent.width
            implicitHeight: Theme.controlLg
            focus: true
            leftPadding: Theme.space10
            rightPadding: Theme.space10
            topPadding: 0
            bottomPadding: 0
            verticalAlignment: TextInput.AlignVCenter
            enabled: field.enabled
            selectByMouse: true
            font.family: field.mono ? Theme.monoFontFamily : Theme.fontFamily
            font.pixelSize: field.mono ? Theme.mono : Theme.textBase
            color: enabled ? Theme.text : Theme.faint
            selectionColor: Theme.selection
            selectedTextColor: Theme.text
            placeholderText: field.placeholder
            placeholderTextColor: enabled ? Theme.muted : Theme.faint
            onAccepted: field.accepted()

            background: Rectangle {
                radius: Theme.radiusControl
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: field.invalid ? Theme.negative : Theme.border

                // A field shows its focus however it got it, as text fields do everywhere
                // (`:focus-visible` matches text fields on click too): typing goes there next.
                FocusRing {
                    shown: input.activeFocus
                    targetRadius: Theme.radiusControl
                }
            }

            FieldMenu {
                id: fieldMenu

                target: input
            }

            Accessible.role: Accessible.EditableText
            Accessible.name: field.label
            Accessible.description: field.problem
        }

        Label {
            objectName: "fieldProblem"
            width: parent.width
            visible: field.invalid
            textStyle: Label.Sm
            tone: Label.Negative
            text: field.problem
            wrapMode: Text.Wrap
        }
    }
}
