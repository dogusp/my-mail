import QtQuick

// Empty header space (DESIGN §3.1): dragging it moves the window, a double click maximises or
// restores it. The drag starts only after the system's drag distance, so taps and double clicks
// still arrive.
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
        onDoubleTapped: area.doubleTapped()
    }
}
