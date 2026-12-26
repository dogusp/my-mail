import QtQuick
import MyMail

// What is waited for (DESIGN §2.8): the spinner and its words ("Unlocking…"), said once when it comes and whenever the words change. With
// reduced motion the words stand alone.
Row {
    id: line

    required property string words
    property bool waiting: true
    property alias textStyle: label.textStyle

    signal announced(string text)

    function say() {
        if (!visible)
            return
        Accessible.announce(words)
        announced(words)
    }

    visible: waiting && words.length > 0
    // A `Row` keeps its size while it is hidden, and `childrenRect` of what is around it counts that.
    width: visible ? implicitWidth : 0
    height: visible ? implicitHeight : 0
    spacing: Theme.reduceMotion ? 0 : Theme.space10

    onVisibleChanged: if (visible) Qt.callLater(line.say)
    onWordsChanged: Qt.callLater(line.say)
    Component.onCompleted: Qt.callLater(line.say)

    Spinner {
        anchors.verticalCenter: parent.verticalCenter
        running: line.visible
    }

    Label {
        id: label

        objectName: "waitingWords"
        anchors.verticalCenter: parent.verticalCenter
        textStyle: Label.Note
        tone: Label.Soft
        text: line.words
    }
}
