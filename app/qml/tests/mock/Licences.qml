import QtQml
import QtQml.Models

// A stand-in for the core's `Licences` (ARCHITECTURE §9.13) in the QML tests: my-mail's own licence, then
// those of everything it is made with.
ListModel {
    id: model

    property int currentRow: 0
    property string text

    property var calls: []

    function show(own: bool) {
        calls = calls.concat(["show " + own])
        selectRow(own ? 0 : 1)
    }
    function selectRow(row: int) {
        calls = calls.concat(["selectRow " + row])
        currentRow = row
        text = get(row).name.toUpperCase() + "\n\nVersion 1.0\n\nPREAMBLE\n"
            + "This licence allows the licensed software to be used, studied, modified and redistributed freely.\n".repeat(12)
    }

    Component.onCompleted: append([["my-mail", "GPL 3 or later"], ["Qt", "LGPL 3"], ["Qt WebEngine", "LGPL 3, BSD"],
        ["SQLite", "Public domain"], ["Ubuntu Sans", "Ubuntu Font Licence"], ["Ubuntu Sans Mono", "Ubuntu Font Licence"],
        ["ammonia", "MIT, Apache 2.0"], ["reqwest", "MIT, Apache 2.0"], ["rusqlite", "MIT"], ["serde", "MIT, Apache 2.0"],
        ["tokio", "MIT"]].map(([name, licence]) => ({ name: name, licence: licence })))
}
