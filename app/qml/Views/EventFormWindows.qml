pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The windows of the events being written (DESIGN §3.29, ARCHITECTURE §9.14): one for each row of the core's `EventForms`, as the writing
// windows are. (Rows come and go one by one, so a window that opens never touches the others.)
Instantiator {
    id: windows

    required property var forms
    required property var question
    // A function that makes the EventFormParts of a form from its id, for the window that shows them.
    required property var partsOf

    function closeForQuit() {
        for (let at = count - 1; at >= 0; --at)
            (objectAt(at) as EventFormWindow).closeForQuit()
    }

    model: forms

    delegate: EventFormWindow {
        id: window

        required property string formId

        owner: formId
        parts: windows.partsOf(formId, window)
        question: windows.question
        visible: true
        // The core has let the form go; what is still shown must not ask it again.
        Component.onDestruction: released = true

        readonly property Connections raising: Connections {
            target: windows.forms

            function onRaiseRequested(wanted: string) {
                if (wanted === window.formId) {
                    window.show()
                    window.raise()
                    window.requestActivate()
                }
            }
        }
    }
}
