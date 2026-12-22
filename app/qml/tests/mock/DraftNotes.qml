import QtQml

// A stand-in for the core's `DraftNotes` (ARCHITECTURE §9.13) in the QML tests: what a writing window says once
// about its draft.
QtObject {
    property string draftId
    property string recoveredText
    property string otherVersionText
    property string linkText

    property var calls: []

    function dismissRecovered() {
        calls = calls.concat(["dismissRecovered"])
        recoveredText = ""
    }
    function showOtherVersion() {
        calls = calls.concat(["showOtherVersion"])
    }
    function keepThisVersion() {
        calls = calls.concat(["keepThisVersion"])
        otherVersionText = ""
    }
    function dismissLink() {
        calls = calls.concat(["dismissLink"])
        linkText = ""
    }
}
