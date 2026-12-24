pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A window's own buttons, as its system has them: the round ones on Linux (DESIGN §3.1), Windows' three (§3.45), and none on
// a Mac, where the system draws its own at the other end (§3.46).
Loader {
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

    anchors.right: parent?.right
    anchors.top: parent?.top
    anchors.bottom: parent?.bottom
    active: Session.system !== "macos"
    sourceComponent: Session.system === "windows" ? caption : round

    Component {
        id: round

        Item {
            implicitWidth: circles.width + circles.anchors.rightMargin

            RoundButtons {
                id: circles

                hostWindow: buttons.hostWindow
                closeText: buttons.closeText
                onToggleRequested: buttons.toggleMaximized()
            }
        }
    }

    Component {
        id: caption

        CaptionButtons {
            hostWindow: buttons.hostWindow
            closeText: buttons.closeText
            onToggleRequested: buttons.toggleMaximized()
        }
    }
}
