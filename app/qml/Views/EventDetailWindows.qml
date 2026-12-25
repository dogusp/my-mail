pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The windows of the events that are open in one (DESIGN §3.28, ARCHITECTURE §9.14): one for each row of the core's `EventWindows`. (Rows
// come and go one by one, so a window that opens never touches the others.)
Instantiator {
    id: windows

    required property var eventWindows
    required property var question
    required property var target
    required property var meetingProposal
    // A function that makes the `EventDetails` of a window from its id, for the window that shows it.
    required property var detailsOf

    function closeForQuit() {
        for (let at = count - 1; at >= 0; --at)
            (objectAt(at) as EventWindow).closeForQuit()
    }

    model: eventWindows

    delegate: EventWindow {
        id: window

        required property string windowId

        owner: windowId
        details: windows.detailsOf(windowId, window)
        question: windows.question
        target: windows.target
        meetingProposal: windows.meetingProposal
        visible: true
        onCloseRequested: windows.eventWindows.close(windowId)
        // The core has let it go; what is still shown must not ask it again.
        Component.onDestruction: released = true

        readonly property Connections raising: Connections {
            target: windows.eventWindows

            function onRaiseRequested(wanted: string) {
                if (wanted === window.windowId) {
                    window.show()
                    window.raise()
                    window.requestActivate()
                }
            }
        }
    }
}
