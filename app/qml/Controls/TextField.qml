import QtQuick
import QtQuick.Templates as T
import MyMail

// A one-line text field (DESIGN §3.3): 36 tall, `window` fill, 1 px `border` (the focus ring
// around it while it has the focus), radius 6, padding 0 10, 14 `text` or, with `mono`,
// 13 `mono`. `label` is shown above it (12 `muted`, 4 px gap) and is its accessible name;
// `problem` is shown under it in 12 `negative` and marks the field invalid. Plain text only.
//
// With `secret` it is a password field (§2.16): dots, and an eye at its end that shows the password until it
// is pressed again or the window loses the keyboard.
FocusScope {
    id: field

    property string label
    // For a screen reader, where what stands over it is no label of its own.
    property string name: label
    property string placeholder
    property string problem
    property bool mono: false
    property bool secret: false
    readonly property bool revealed: secret && eye.checked
    property alias text: line.text
    readonly property alias input: line
    // Something is wrong with it that is said elsewhere, and what screen readers hear of it.
    property bool wrong: false
    property string spokenProblem: problem
    readonly property bool invalid: wrong || problem.length > 0

    signal accepted()
    signal announced(string text)

    // What is wrong with it is said when it comes and when it is another; not where the owner says it itself.
    property bool saysProblem: true
    onProblemChanged: {
        if (problem.length === 0)
            return
        conceal()
        Qt.callLater(field.say)
    }
    function say() {
        if (!saysProblem || !visible || problem.length === 0)
            return
        line.Accessible.announce(problem)
        announced(problem)
    }

    // Nobody who comes back to the window finds a password standing there.
    readonly property bool windowActive: Window.active
    onWindowActiveChanged: if (!windowActive) conceal()
    onSecretChanged: conceal()
    // Every new password starts hidden: after another card, for another account, and after one that was wrong.
    onVisibleChanged: conceal()
    onLabelChanged: conceal()

    function conceal() {
        eye.checked = false
    }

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
            id: line

            objectName: "fieldInput"
            width: parent.width
            implicitHeight: Theme.controlLg
            focus: true
            leftPadding: Theme.space10
            rightPadding: field.secret ? eye.width + Theme.space4 : Theme.space10
            topPadding: 0
            bottomPadding: 0
            verticalAlignment: TextInput.AlignVCenter
            enabled: field.enabled
            selectByMouse: true
            font.family: field.mono ? Theme.monoFontFamily : Theme.fontFamily
            font.pixelSize: field.mono ? Theme.mono : Theme.textBase
            color: enabled ? Theme.text : Theme.faint
            selectionColor: Theme.textMarked
            selectedTextColor: Theme.textMarkedOn
            placeholderText: field.placeholder
            placeholderTextColor: enabled ? Theme.muted : Theme.faint
            echoMode: field.secret && !field.revealed ? TextInput.Password : TextInput.Normal
            inputMethodHints: field.secret ? Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                                           : Qt.ImhNone
            onAccepted: field.accepted()

            background: Rectangle {
                radius: Theme.radiusControl
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: field.invalid ? Theme.negative : Theme.border

                // A field shows its focus however it got it, as text fields do everywhere
                // (`:focus-visible` matches text fields on click too): typing goes there next.
                FocusRing {
                    shown: line.activeFocus
                    targetRadius: Theme.radiusControl
                }
            }

            // The template draws no placeholder of its own.
            Text {
                objectName: "fieldPlaceholder"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: line.leftPadding
                anchors.rightMargin: line.rightPadding
                anchors.verticalCenter: parent.verticalCenter
                visible: line.length === 0 && line.preeditText.length === 0
                text: line.placeholderText
                textFormat: Text.PlainText
                font: line.font
                color: line.placeholderTextColor
                elide: Text.ElideRight
                Accessible.ignored: true
            }

            FieldMenu {
                id: fieldMenu

                target: line
            }

            IconButton {
                id: eye

                objectName: "showPassword"
                anchors.right: parent.right
                anchors.rightMargin: Theme.space2
                anchors.verticalCenter: parent.verticalCenter
                visible: field.secret
                checkable: true
                iconName: "eye"
                idleColor: checked ? Theme.accent : Theme.muted
                activeColor: checked ? Theme.accent : Theme.text
                text: "Show the password"
                Accessible.role: Accessible.CheckBox
                Accessible.checkable: true
                Accessible.checked: checked
            }

            Accessible.role: Accessible.EditableText
            Accessible.name: field.name
            Accessible.description: field.spokenProblem
            Accessible.passwordEdit: field.secret
        }

        Label {
            objectName: "fieldProblem"
            width: parent.width
            visible: field.problem.length > 0
            textStyle: Label.Sm
            tone: Label.Negative
            text: field.problem
            wrapMode: Text.Wrap
        }
    }
}
