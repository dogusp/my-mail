import QtQuick
import MyMail

// Run by many_views.rs: twelve views of moving pages, which end and begin anew while others are drawn. A
// view's turn is over by what the others do, never by the clock, so a busy computer only makes it slower:
// when `most` pages are on screen the oldest of them goes, and with every third page that comes, one that
// is still on its way goes as well.
//
// Beside them small views end while my-mail still looks whether they are drawn. Qt's render thread jumps
// to an address that is gone when such a look ends with its view (QTBUG-152921), or it deletes the look
// while the main thread sends its signal, and the main thread crashes.
//
// "BEAT" says that the interface still runs. "DONE" comes when `enough` pages were shown, "FAILED" when no
// more come.
Window {
    id: root

    readonly property var pages: @PAGES@
    readonly property int most: 4
    readonly property int enough: @ENOUGH@
    // So many beats without a new page, and none will come.
    readonly property int patience: 40

    property int begun: 0
    property int shown: 0
    property int unfinished: 0
    // Slots, the oldest first.
    property var drawn: []
    property var waiting: []

    width: 900
    height: 900
    visible: true

    function without(slots: var, slot: var): var {
        return slots.filter((one) => one !== slot)
    }

    function begins(slot: var) {
        begun += 1
        waiting.push(slot)
    }

    function shows(slot: var) {
        shown += 1
        watch.still = 0
        waiting = without(waiting, slot)
        drawn.push(slot)
        if (shown >= enough) {
            end(true, "")
            return
        }
        if (drawn.length > most)
            drawn.shift().renew()
        if (shown % 3 === 0 && waiting.length > 0) {
            unfinished += 1
            waiting.shift().renew()
        }
    }

    // A page that is loaded again, or cannot be shown, is not on screen.
    function hides(slot: var) {
        if (drawn.includes(slot)) {
            drawn = without(drawn, slot)
            waiting.push(slot)
        }
    }

    function end(well: bool, reason: string) {
        watch.stop()
        console.info((well ? "DONE " : "FAILED ") + reason + shown + " pages were shown, " + begun
                     + " views begun, " + unfinished + " ended before their page came")
        Qt.exit(well ? 0 : 1)
    }

    Repeater {
        model: root.pages

        Loader {
            id: slot

            required property string modelData
            required property int index

            function renew() {
                active = false
                active = true
            }

            x: (index % 3) * 300
            y: Math.floor(index / 3) * 225
            width: 290
            height: 215
            sourceComponent: MailBodyView {
                page: slot.modelData
                maximumHeight: 210
                onShownChanged: {
                    if (shown)
                        root.shows(slot)
                    else
                        root.hides(slot)
                }
                onBodyStateChanged: {
                    if (bodyState === "failed")
                        root.end(false, "a page could not be shown; ")
                }
            }
            onLoaded: root.begins(slot)
        }
    }

    MailBody {
        id: mail
    }

    Component {
        id: small

        Rectangle {
            signal looked(bool drawn)

            y: 880
            width: 20
            height: 20
        }
    }

    // Until the application ends: it ends with looks on their way, too.
    Timer {
        interval: 8
        running: true
        repeat: true
        onTriggered: {
            for (let i = 0; i < 30; ++i) {
                const view = small.createObject(root.contentItem)
                mail.look(view)
                view.destroy()
            }
        }
    }

    Timer {
        id: watch

        property int still: 0

        interval: 500
        running: true
        repeat: true
        onTriggered: {
            console.info("BEAT")
            still += 1
            if (still > root.patience)
                root.end(false, "no page came for " + root.patience + " half seconds; ")
        }
    }
}
