pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Minimise, Maximise or Restore, and Close on Windows (DESIGN §3.45): three of `captionButtonWidth` ×
// `captionButtonHeight` that fill the window's upper right corner.
//
// Maximise belongs to the system, which shows its snap layouts beside it: the pointer's part there is told by
// the window's `chrome` and not by Qt. The keyboard reaches it as the others.
Row {
    id: buttons

    // The window they act on.
    required property var hostWindow
    property string closeText: "Close"
    readonly property bool maximised: hostWindow.visibility === Window.Maximized
    readonly property var chrome: hostWindow.chrome ?? null

    signal toggleRequested()

    CaptionButton {
        objectName: "minimiseButton"
        text: "Minimise"
        iconName: "window-minimize"
        windowActive: Window.active
        onClicked: buttons.hostWindow.showMinimized()
    }

    CaptionButton {
        objectName: "maximiseButton"
        text: buttons.maximised ? "Restore" : "Maximise"
        iconName: buttons.maximised ? "window-restore" : "window-maximize"
        windowActive: Window.active
        // The layouts take the place of a tooltip.
        hasToolTip: visualFocus
        overBySystem: buttons.chrome?.maximiseHovered ?? false
        downBySystem: buttons.chrome?.maximisePressed ?? false
        onClicked: buttons.toggleRequested()
    }

    CaptionButton {
        objectName: "closeButton"
        text: buttons.closeText
        iconName: "window-close"
        windowActive: Window.active
        closes: true
        onClicked: buttons.hostWindow.close()
    }

    Connections {
        target: buttons.chrome

        function onMaximiseClicked() {
            buttons.toggleRequested()
        }
    }
}
