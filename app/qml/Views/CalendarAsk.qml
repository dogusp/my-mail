pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Every question the calendar asks (DESIGN §3.27, §3.29). "Which ones do you want to change?" is a menu at what asked it, everything
// else a dialog. The core (`question`) writes both and is told the answer; closing either in another way is the way back, which
// changes nothing.
Item {
    id: host

    required property var question
    // Where the menu opens: the event, or the button that was pressed.
    property Item anchorItem: null
    property bool byKeyboard: true
    readonly property alias menu: which
    // It waits for an answer.
    readonly property bool engaged: which.engaged || asked.keeper.engaged
    readonly property alias dialog: asked

    function show() {
        const kind = question.kind
        if (kind === "which") {
            asked.close()
            which.answered = false
            which.show(question.choices, anchorItem ?? host, null, true, false)
        } else if (kind.length > 0) {
            which.answered = true
            which.close()
            asked.answered = false
            asked.message = ""
            if (asked.visible)
                asked.takeFocus()
            else
                asked.openFromKeyboard()
        } else {
            which.answered = asked.answered = true
            which.close()
            asked.close()
        }
    }

    Component.onCompleted: if (question.kind.length > 0) Qt.callLater(show)
    Connections {
        target: host.question

        function onSerialChanged() {
            host.show()
        }
    }

    CalendarMenu {
        id: which

        property bool answered: false

        objectName: "calendarWhich"
        name: host.question.title
        heading: host.question.title
        leastWidth: Theme.scaled(host.question.dragged ? Theme.seriesMenuDragWidth : Theme.seriesMenuWidth)
        onChosen: (id) => {
            answered = true
            host.question.choose(id)
        }
        onClosed: {
            if (!answered)
                host.question.back()
        }
    }

    CalendarQuestionDialog {
        id: asked

        property bool answered: false

        question: host.question
        onDone: answered = true
        onClosed: {
            if (!answered)
                host.question.back()
        }
    }
}
