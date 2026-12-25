import QtQml
import QtQml.Models

// A stand-in for the core's `CalendarZones` (ARCHITECTURE §9.14) in the QML tests: the second time zone by its city, or none.
ListModel {
    id: model

    property int markedRow: -1
    property string markedText
    property string emptyText

    signal finished()

    property var calls: []
    readonly property var cities: [["Lisbon", "UTC+0 · one hour earlier"], ["Istanbul", "UTC+3 · 2 hours later"],
                                   ["Lima", "UTC-5 · 6 hours earlier"], ["Tokyo", "UTC+9 · 8 hours later"]]

    function record(call: string) {
        calls = calls.concat([call])
    }

    function fill(text: string) {
        const wanted = text.toLowerCase()
        const found = wanted.length === 0 ? [] : cities.filter(([city]) => city.toLowerCase().startsWith(wanted))
        clear()
        found.forEach(([city, note], at) => append({ heading: at === 0 ? "Matches" : "", separated: false, city: city,
                                                     marks: "0+" + wanted.length, note: note }))
        if ("none".startsWith(wanted))
            append({ heading: "", separated: found.length > 0, city: "None", marks: "", note: "" })
        append({ heading: "", separated: found.length > 0 && !"none".startsWith(wanted), city: "Berlin", marks: "", note: "this computer · UTC+1" })
        append({ heading: "", separated: false, city: "London", marks: "", note: "mailbox · UTC+0" })
        emptyText = wanted.length > 0 && found.length === 0 ? "No city or time zone matches “" + text + "”." : ""
        moveMark(-count)
    }

    function open() {
        record("open")
        fill("")
    }
    function search(text: string) {
        record("search " + text)
        fill(text)
    }
    function moveMark(step: int) {
        markedRow = Math.max(0, Math.min(count - 1, markedRow + step))
        const { city, note } = get(markedRow)
        markedText = note.length > 0 ? city + ", " + note : city
    }
    function choose(row: int) {
        record("choose " + get(row).city)
        finished()
    }
}
