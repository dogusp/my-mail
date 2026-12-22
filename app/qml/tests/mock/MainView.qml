import QtQml
import MyMail

// A stand-in for the core's `MainView` (ARCHITECTURE §9.3) in the QML tests: how the main window is
// laid out, kept between runs by the core.
QtObject {
    // 0: the design's own width.
    property int folderPaneWidth: 0
    property int listPaneWidth: 0
    property bool folderPaneShown: true
    property bool previews: true
    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setFolderPaneWidth(width: int) {
        record("setFolderPaneWidth " + width)
        folderPaneWidth = width
    }
    function setListPaneWidth(width: int) {
        record("setListPaneWidth " + width)
        listPaneWidth = width
    }
    function setFolderPaneShown(shown: bool) {
        record("setFolderPaneShown " + shown)
        folderPaneShown = shown
    }
    function setPreviews(shown: bool) {
        record("setPreviews " + shown)
        previews = shown
    }
    // The density itself is read from Session, as every token is (Theme.compact).
    function setCompact(compact: bool) {
        record("setCompact " + compact)
        Session.compactDensity = compact
    }
}
