import QtQuick
import MyMail

// Run by many_views.rs: twelve views of moving pages, each of which ends and begins anew all the time.
// "BEAT" says that the interface still runs.
Window {
    id: root

    readonly property var pages: @PAGES@
    readonly property int beats: 60
    property int begun: 0
    property int shown: 0

    width: 900
    height: 900
    visible: true

    Repeater {
        model: root.pages

        Loader {
            id: slot

            required property string modelData
            required property int index

            x: (index % 3) * 300
            y: Math.floor(index / 3) * 225
            width: 290
            height: 215
            sourceComponent: MailBodyView {
                page: slot.modelData
                maximumHeight: 210
                onShownChanged: if (shown) root.shown += 1
            }
            onLoaded: root.begun += 1

            Timer {
                interval: 400 + slot.index * 70
                running: true
                repeat: true
                onTriggered: {
                    slot.active = false
                    slot.active = true
                }
            }
        }
    }

    Timer {
        property int beat: 0

        interval: 500
        running: true
        repeat: true
        onTriggered: {
            console.info("BEAT")
            beat += 1
            if (beat < root.beats)
                return
            // Views that never got as far as a page prove nothing.
            console.info((root.shown > root.begun / 4 ? "DONE " : "FAILED ") + root.shown + " of " + root.begun
                         + " views were shown")
            Qt.exit(root.shown > root.begun / 4 ? 0 : 1)
        }
    }
}
