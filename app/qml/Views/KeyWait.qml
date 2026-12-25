import QtQuick
import MyMail

// What a step waits for, and what went wrong with it.
Column {
    id: wait

    required property var keys

    visible: keys.busy && keys.busyText.length > 0 || keys.problem.length > 0
    width: parent ? parent.width : implicitWidth
    spacing: Theme.space8

    Row {
        objectName: "keyWait"
        visible: wait.keys.busy && wait.keys.busyText.length > 0
        spacing: Theme.space10

        Spinner {
            anchors.verticalCenter: parent.verticalCenter
            running: wait.keys.busy
        }

        Label {
            textStyle: Label.Note
            tone: Label.Soft
            text: wait.keys.busyText
        }
    }

    Label {
        objectName: "keyProblem"
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Negative
        wrapMode: Text.Wrap
        text: wait.keys.problem
    }
}
