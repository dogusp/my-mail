pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Minimise, Maximise or Restore, and Close (DESIGN §3.1): three circles in the upper right corner of a window
// that draws its own title bar, `titleCircleInset` from its edges. No red close: calm, and the same everywhere.
//
// It lies in the header's right end from top to bottom, and all of it can be pressed: the whole height, half of
// the gap to the neighbour, and for Close everything as far as the corner. A floating window is resized at its
// edges, so there it ends where that band begins.
Row {
    id: buttons

    // The window they act on.
    required property var hostWindow
    // What closing does, where it does more than close ("Close and keep the draft").
    property string closeText: "Close"

    readonly property bool maximised: hostWindow.visibility === Window.Maximized
    readonly property bool floating: !maximised && hostWindow.visibility !== Window.FullScreen
    // How far the band of a floating window reaches into the header, which begins inside the frame's line.
    readonly property int band: floating ? Theme.resizeBand - Theme.borderWidth : 0
    readonly property int halfGap: Math.floor(Theme.titleCircleGap / 2)

    function toggleMaximized() {
        if (maximised)
            hostWindow.showNormal()
        else
            hostWindow.showMaximized()
    }

    anchors.right: parent?.right
    anchors.rightMargin: band
    anchors.bottom: parent?.bottom

    component Circle: TitleButton {
        windowActive: Window.active
        before: Theme.titleCircleGap - buttons.halfGap
        after: buttons.halfGap
        above: Theme.titleCircleInset - buttons.band
        below: Theme.titleCircleInset
    }

    Circle {
        objectName: "minimiseButton"
        before: Theme.headerButtonsGap / 2
        text: "Minimise"
        iconName: "window-minimize"
        onClicked: buttons.hostWindow.showMinimized()
    }

    Circle {
        objectName: "maximiseButton"
        text: buttons.maximised ? "Restore" : "Maximise"
        iconName: buttons.maximised ? "window-restore" : "window-maximize"
        onClicked: buttons.toggleMaximized()
    }

    Circle {
        objectName: "closeButton"
        after: Theme.titleCircleInset - buttons.band
        text: buttons.closeText
        iconName: "window-close"
        onClicked: buttons.hostWindow.close()
    }
}
