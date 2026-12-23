import QtQuick
import MyMail

// A time of the day (DESIGN §3.13): the usual ones as chips, and a field for any other. Where they do not fit
// beside each other (large text), the chips have a line of their own.
Item {
    id: timeChoice

    property list<string> usualTimes
    property string time
    property string problem

    signal chosen(string time)
    signal accepted()

    readonly property bool stacked: chips.implicitWidth + Theme.space8 + field.implicitWidth > width

    implicitHeight: stacked ? field.height + Theme.space8 + chips.implicitHeight : field.height

    Label {
        anchors.verticalCenter: field.verticalCenter
        width: Math.max(0, (timeChoice.stacked ? field.x : chips.x) - Theme.space8)
        textStyle: Label.Md
        tone: Label.Muted
        text: "Time"
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    ChipGroup {
        id: chips

        objectName: "usualTimes"
        x: timeChoice.stacked ? 0 : field.x - Theme.space8 - width
        y: timeChoice.stacked ? field.height + Theme.space8 : Math.round((field.height - height) / 2)
        width: Math.min(implicitWidth, timeChoice.width)
        labels: timeChoice.usualTimes
        currentIndex: timeChoice.usualTimes.indexOf(timeChoice.time)
        onChosen: (index) => timeChoice.chosen(timeChoice.usualTimes[index])
        Accessible.name: "Usual times"
    }

    TimeField {
        id: field

        objectName: "timeField"
        x: timeChoice.width - width
        value: timeChoice.time
        invalid: timeChoice.problem.length > 0
        problem: timeChoice.problem
        onTyped: (text) => timeChoice.chosen(text)
        onAccepted: timeChoice.accepted()
    }
}
