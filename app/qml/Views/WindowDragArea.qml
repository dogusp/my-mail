import QtQuick
import MyMail

// Empty header space (DESIGN §3.1): dragging it moves the window, a double click maximises or
// restores it. The drag starts only after the system's drag distance, so taps and double clicks
// still arrive. On Windows a right click opens the system's menu of the window (§3.45); on a Mac a double click does what
// the user has set there (§3.46).
Item {
    id: area

    required property var hostWindow

    signal doubleTapped()

    objectName: "dragArea"

    DragHandler {
        target: null
        onActiveChanged: if (active) area.hostWindow.startSystemMove()
    }

    TapHandler {
        objectName: "titleTapHandler"
        acceptedButtons: Qt.LeftButton
        gesturePolicy: TapHandler.DragThreshold
        onDoubleTapped: {
            if (Session.system === "macos")
                area.hostWindow.chrome?.titleDoubleClicked()
            else
                area.doubleTapped()
        }
    }

    TapHandler {
        objectName: "titleMenuHandler"
        enabled: Session.system === "windows"
        acceptedButtons: Qt.RightButton
        onTapped: area.hostWindow.chrome?.showMenu()
    }
}
