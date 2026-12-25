import QtQml

// A stand-in for the core's `SmallMonth` in the QML tests: December 2026 with the work week of the 15th on screen.
QtObject {
    id: month

    property string title: "December 2026"
    property var weekdays: ["M", "T", "W", "T", "F", "S", "S"]
    property var weeks: ["49", "50", "51", "52", "53"]
    property var cells: Array.from({ length: 35 }, (_, at) => ({
        number: String(at === 0 ? 30 : at > 31 ? at - 31 : at), today: at === 15, outside: at === 0 || at > 31, shown: at >= 14 && at <= 18,
        spoken: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][at % 7] + " "
                + (at === 0 ? "30 November" : at > 31 ? (at - 31) + " January" : at + " December") + (at === 15 ? ", today" : "") + ", week " + (49 + Math.floor(at / 7))
    }))
    property int cursor: 15
    property var calls: []

    signal announcement(string text)

    function record(call: string) { calls = calls.concat([call]) }
    function goMonth(step: int) { record("goMonth " + step) }
    function moveCursor(cells: int) {
        record("moveCursor " + cells)
        cursor = Math.max(0, Math.min(34, cursor + cells))
        announcement(this.cells[cursor].spoken)
    }
    function choose(cell: int) {
        record("choose " + cell)
        cursor = cell
    }
}
