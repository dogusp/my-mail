pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The windows of single messages (ARCHITECTURE §9.13): one for each row of the core's `OpenMessages`. Rows
// come and go one by one, so a window that opens never touches the others.
Instantiator {
    id: windows

    required property var messageWindows
    // The core's commands, which act on the message of the window in front.
    required property var commands
    // As in MessageWindow; `compose` says which answer wants the keyboard.
    property var tools: null
    property var compose: null
    property var partsOf: null
    property var personCard: null
    required property Component htmlView

    signal signaturesRequested()

    // The window in front, empty while that is another one.
    property string front

    // my-mail quits, which it does only when no window is left.
    function closeForQuit() {
        for (let at = count - 1; at >= 0; --at)
            (objectAt(at) as MessageWindow)?.closeForQuit()
    }

    model: messageWindows

    delegate: MessageWindow {
        id: window

        required property string windowId
        required replyDraft
        required reading

        commands: windows.commands
        tools: windows.tools
        partsOf: windows.partsOf
        personCard: windows.personCard
        htmlView: windows.htmlView
        visible: true
        onActiveChanged: {
            if (active)
                windows.front = windowId
            else if (windows.front === windowId)
                windows.front = ""
            windows.messageWindows.setActive(windowId, active)
        }
        onSignaturesRequested: windows.signaturesRequested()
        onCloseRequested: windows.messageWindows.close(windowId)
        onResized: (width, height) => windows.messageWindows.keepSize(width, height)
        // The core has let it go; what is still shown must not ask it again.
        Component.onDestruction: {
            released = true
            if (windows.front === windowId)
                windows.front = ""
        }
        // Once: a window that is there keeps its size when another one is changed.
        Component.onCompleted: {
            if (windows.messageWindows.windowWidth > 0 && windows.messageWindows.windowHeight > 0) {
                const kept = Qt.size(windows.messageWindows.windowWidth, windows.messageWindows.windowHeight)
                const fitting = window.chrome.fitting(window, kept)
                width = fitting.width
                height = fitting.height
            }
        }

        function comeToFront() {
            window.show()
            window.raise()
            window.requestActivate()
        }

        readonly property Connections raising: Connections {
            target: windows.messageWindows

            function onRaiseRequested(wanted: string) {
                if (wanted === window.windowId)
                    window.comeToFront()
            }
        }

        readonly property Connections answering: Connections {
            target: windows.compose

            function onRaiseRequested(draftId: string) {
                if (draftId.length === 0 || draftId !== window.replyDraft)
                    return
                window.comeToFront()
                window.focusReply()
            }
        }
    }
}
