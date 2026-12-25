import QtQml

// A stand-in for the core's `CalendarDate` in the QML tests: it knows two dates.
QtObject {
    property string understood
    property string problem
    property bool canGo: false
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function openWith() {
        record("openWith")
        setText("")
    }
    function setText(text: string) {
        understood = ({ "4 jan": "Monday 4 January 2027", "tomorrow": "Wednesday 16 December 2026" })[text] ?? ""
        problem = text.length > 0 && understood.length === 0 ? "No date matches “" + text + "”" : ""
        canGo = understood.length > 0
    }
    function go() {
        record("go")
        finished()
    }
}
