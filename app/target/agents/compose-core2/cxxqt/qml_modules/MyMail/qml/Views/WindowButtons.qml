import QtQuick
import MyMail

// Minimise, Maximise or Restore, and Close (DESIGN §3.1): 32 px icon buttons, 2 px apart. No red
// close: calm, and the same everywhere.
Row {
    id: buttons

    // The window they act on.
    required property var hostWindow
    // What closing does, where it does more than close ("Close and keep the draft").
    property string closeText: "Close"

    function toggleMaximized() {
        if (hostWindow.visibility === Window.Maximized)
            hostWindow.showNormal()
        else
            hostWindow.showMaximized()
    }

    spacing: Theme.space2

    IconButton {
        objectName: "minimiseButton"
        text: "Minimise"
        iconName: "window-minimize"
        iconSize: Theme.iconSm
        onClicked: buttons.hostWindow.showMinimized()
    }

    IconButton {
        objectName: "maximiseButton"
        text: buttons.hostWindow.visibility === Window.Maximized ? "Restore" : "Maximise"
        iconName: buttons.hostWindow.visibility === Window.Maximized ? "window-restore"
                                                                     : "window-maximize"
        iconSize: Theme.iconSm
        onClicked: buttons.toggleMaximized()
    }

    IconButton {
        objectName: "closeButton"
        text: buttons.closeText
        iconName: "window-close"
        iconSize: Theme.iconSm
        onClicked: buttons.hostWindow.close()
    }
}
