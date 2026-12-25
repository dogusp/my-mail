import QtQuick
import MyMail

// A stand-in for the Rust `WindowChrome` object (app/src/bridge/window_chrome.rs) in the QML tests.
QtObject {
    property bool corners: false
    property bool maximiseHovered: false
    property bool maximisePressed: false
    property real buttonsEnd: 0

    signal dressed()
    signal maximiseClicked()

    // What the window asked for: [own] and { place, scale }.
    property var dresses: []
    property var places: []
    property int menus: 0
    property int doubleClicks: 0

    function dress(window: QtObject, own: bool) {
        dresses = dresses.concat([own])
        dressed()
    }

    function fitting(window: QtObject, wanted: size): size {
        return Qt.size(Math.min(wanted.width, Session.room.width), Math.min(wanted.height, Session.room.height))
    }

    // A room that begins at 24, and 28 added above a window.
    function opening(window: QtObject, wanted: size): rect {
        const size = fitting(window, wanted)
        const added = Session.system === "macos" ? 28 : 0
        return Qt.rect((Session.room.width - size.width) / 2, 24 + (Session.room.height - size.height) / 2 + added,
                       size.width, size.height - added)
    }

    function placeMaximise(place: rect, scale: real) {
        // As it is now: `place` itself would go on changing with what was handed over.
        places = places.concat([{ place: Qt.rect(place.x, place.y, place.width, place.height), scale: scale }])
    }

    function showMenu() {
        menus += 1
    }

    function titleDoubleClicked() {
        doubleClicks += 1
    }
}
