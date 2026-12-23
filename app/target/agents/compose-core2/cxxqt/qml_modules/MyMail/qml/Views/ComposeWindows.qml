pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The writing windows (ARCHITECTURE §9.7): one for each row of the core's
// `Compose`. (Rows come and go one by one, so a window that opens never touches the others.)
Instantiator {
    id: windows

    required property var compose
    // A function that makes the ComposeParts of a draft from its id, for the window that shows them.
    required property var partsOf

    signal signaturesRequested()

    function closeForQuit() {
        for (let at = count - 1; at >= 0; --at)
            (objectAt(at) as ComposeWindow).closeForQuit()
    }

    model: compose

    delegate: ComposeWindow {
        id: window

        required property string draftId

        parts: windows.partsOf(draftId, window)
        visible: true
        onSignaturesRequested: windows.signaturesRequested()
        // The core has let the draft go; what is still shown must not ask it again.
        Component.onDestruction: released = true

        readonly property Connections raising: Connections {
            target: windows.compose

            function onRaiseRequested(wanted: string) {
                if (wanted === window.draftId) {
                    window.show()
                    window.raise()
                    window.requestActivate()
                }
            }
        }
    }
}
