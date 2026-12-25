import QtQml.Models

// A stand-in for the core's `EventDraftFiles` (ARCHITECTURE §9.14): the files of an event that is written.
ListModel {
    id: model

    property string formId

    property string problems

    signal announcement(string text)

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function removeRow(row: int) {
        record("removeRow " + row)
        remove(row)
    }

    function tryAgain(row: int) {
        record("tryAgain " + row)
        setProperty(row, "status", "uploading")
    }

    function file(changes: var): var {
        return Object.assign({ name: "agenda.pdf", note: "240 KB", shortNote: "240 KB", status: "ready",
                               progress: 1 }, changes)
    }

    function fill() {
        clear()
        append(file({}))
        append(file({ name: "photos.zip", note: "18.4 MB · uploading, 62%", shortNote: "uploading, 62%",
                      status: "uploading", progress: 0.62 }))
        append(file({ name: "recording.mov", note: "412 MB · the limit is 150 MB",
                      shortNote: "412 MB · the limit is 150 MB", status: "refused", progress: 0 }))
        append(file({ name: "notes.docx", note: "Couldn't upload.", shortNote: "Couldn't upload.",
                      status: "failed", progress: 0 }))
    }
}
