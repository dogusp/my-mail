import QtQuick
import MyMail

// The frame of a window of the calendar (DESIGN §3.28, §3.29), as a message's and the writing window have it: our title bar with its
// words in the middle, or the desktop's. What is in it is its `default` content.
Window {
    id: window

    default property alias content: inside.data
    // What the × does, for screen readers.
    property string closeText: "Close"
    // The core has let it go: the window may close.
    property bool released: false

    signal closeRequested()
    // The size the user gave it, for the next one.
    signal resized(int width, int height)

    readonly property bool floating: Session.ownTitleBar && visibility !== Window.Maximized && visibility !== Window.FullScreen
    readonly property bool rounded: floating && Session.compositing
    readonly property int frameWidth: floating ? Theme.borderWidth : 0

    // Where the keyboard focus goes, for the debug log, as the main window says it.
    onActiveFocusItemChanged: {
        const item = window.activeFocusItem
        Session.focusMoved(item ? item.objectName : "", item ? item.toString().replace(/[_(].*$/, "") : "")
    }

    // With the desktop's title bar the desktop draws the frame, the title and the buttons.
    flags: Session.ownTitleBar ? Qt.Window | Qt.FramelessWindowHint : Qt.Window
    color: Theme.none

    onClosing: (close) => {
        if (released)
            return
        close.accepted = false
        closeRequested()
    }
    onWidthChanged: settled.restart()
    onHeightChanged: settled.restart()

    Timer {
        id: settled

        interval: Theme.typingRest
        onTriggered: if (window.visible && window.visibility === Window.Windowed) window.resized(window.width, window.height)
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.window
        radius: window.rounded ? Theme.radiusCard : 0
        border.width: window.frameWidth
        border.color: Theme.border
    }

    FocusScope {
        anchors.fill: parent
        anchors.margins: window.frameWidth
        focus: true

        FocusScope {
            id: inside

            anchors.fill: parent
            anchors.topMargin: Session.ownTitleBar ? Theme.headerHeight : 0
            // Its lower corners are the window's.
            anchors.bottomMargin: window.rounded ? Theme.radiusCard - window.frameWidth : 0
            focus: true
        }

        Item {
            visible: Session.ownTitleBar
            width: parent.width
            height: Theme.headerHeight

            WindowDragArea {
                anchors.fill: parent
                hostWindow: window
                onDoubleTapped: buttons.toggleMaximized()
            }
            AnyScriptLabel {
                objectName: "windowTitle"
                anchors.fill: parent
                anchors.leftMargin: Theme.titleButtonsZone + Theme.space12
                anchors.rightMargin: Theme.titleButtonsZone + Theme.space12
                horizontalAlignment: Text.AlignHCenter
                textStyle: Label.Md
                tone: Label.Soft
                text: window.title
                elide: Text.ElideRight
                Accessible.role: Accessible.TitleBar
            }
            WindowButtons {
                id: buttons

                hostWindow: window
                closeText: window.closeText
            }
            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                anchors.bottom: parent.bottom
                color: Theme.border
            }
        }
    }

    WindowResizeBand {
        anchors.fill: parent
        hostWindow: window
        visible: window.floating
    }

    Shortcut {
        sequence: "Ctrl+W"
        onActivated: window.closeRequested()
    }
}
