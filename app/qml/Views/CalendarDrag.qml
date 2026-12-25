import QtQuick
import QtQuick.Effects
import MyMail

// Dragging an event (DESIGN §3.29): over the grid it moves in the steps the core knows, over the left pane it goes to another
// calendar. This lies over both, draws the label beside the pointer and tells the core where the pointer is; the old and the new
// place are rows of the model. The keys do the same without it (§4.4).
Item {
    id: drag

    required property var calendar
    // The left pane, if there is one beside the grid.
    property CalendarPane pane: null

    // The view the event was taken from: `timeAt(point) -> { day, minute }`, `scrollNear(point)`.
    property var view: null
    property bool active: false
    property bool atEnd: false
    property bool fine: false
    property point at
    readonly property int calendarRow: active && pane && pane.dropRow >= 0 ? pane.dropRow : -1

    function begin(from: var, row: int, atEnd: bool, scenePoint: point) {
        view = from
        const time = from.timeAt(scenePoint)
        calendar.grab(row, time.day, time.minute, atEnd)
        drag.atEnd = atEnd
        active = calendar.dragging
        if (active)
            follow(scenePoint, false)
    }

    function follow(scenePoint: point, fine: bool) {
        if (!active)
            return
        drag.fine = fine
        at = scenePoint
        const inPane = pane && pane.visible ? pane.mapFromItem(null, scenePoint.x, scenePoint.y) : null
        if (inPane && !atEnd && pane.contains(inPane)) {
            const row = pane.rowAt(inPane)
            pane.dropRow = row >= 0 && pane.calendars.takes(row) ? row : -1
            return
        }
        if (pane)
            pane.dropRow = -1
        const time = view.timeAt(scenePoint)
        calendar.dragTo(time.day, time.minute, fine)
    }

    // The button was let go. Over the pane only a calendar takes it.
    function drop() {
        if (!active)
            return
        const row = calendarRow
        const outside = pane && pane.visible && !atEnd && pane.contains(pane.mapFromItem(null, at.x, at.y))
        end()
        if (row >= 0)
            calendar.dropOnCalendar(pane.calendars.idOf(row))
        else if (outside)
            calendar.putBack()
        else
            calendar.drop()
    }

    function end() {
        active = false
        view = null
        if (pane)
            pane.dropRow = -1
    }

    // Esc, or the core gave up on it.
    Connections {
        target: drag.calendar

        function onDraggingChanged() {
            if (!drag.calendar.dragging)
                drag.end()
        }
    }

    // Near the edge of the hours they go on.
    FrameAnimation {
        running: drag.active && drag.calendarRow < 0
        onTriggered: {
            if (drag.view?.scrollNear(drag.at, frameTime))
                drag.follow(drag.at, drag.fine)
        }
    }

    readonly property point here: mapFromItem(null, at.x, at.y)

    RectangularShadow {
        visible: label.visible
        anchors.fill: label
        radius: label.radius
        offset: Qt.vector2d(Theme.shadowPopupOffsetX, Theme.shadowPopupOffsetY)
        blur: Theme.shadowPopupBlur
        color: Theme.shadowPopupColor
    }
    Rectangle {
        id: label

        objectName: "calendarDragLabel"
        visible: drag.active && (day.text.length > 0 || onto.visible)
        // Beside the pointer, and never outside the window.
        x: Math.round(Math.max(0, Math.min(drag.width - width, drag.here.x + Theme.dragLabelOffset)))
        y: Math.round(Math.max(0, Math.min(drag.height - height, drag.here.y + Theme.dragLabelOffset)))
        width: Math.min(2 * Theme.space12 + (onto.visible ? onto.implicitWidth : day.width + (time.text.length > 0 ? Theme.space4 + time.width : 0)),
                        drag.width)
        height: Theme.controlLg
        radius: Theme.radiusFloating
        color: Theme.raised
        border.width: Theme.borderWidth
        border.color: Theme.borderStrong

        Label {
            id: day

            objectName: "dragDay"
            visible: !onto.visible
            x: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Md
            tone: Label.Soft
            // The time stands behind it, where one is meant.
            text: drag.calendar.dragDayText + (time.text.length > 0 ? "," : "")
            Accessible.ignored: true
        }
        Label {
            id: time

            objectName: "dragTime"
            visible: !onto.visible
            x: day.x + day.width + Theme.space4
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Md
            weight: Theme.weightSemiBold
            font.features: { "tnum": 1 }
            text: drag.calendar.dragTimeText
            Accessible.ignored: true
        }
        MatchText {
            id: onto

            objectName: "dragOnto"
            visible: drag.calendarRow >= 0
            x: Theme.space12
            width: parent.width - 2 * x
            anchors.verticalCenter: parent.verticalCenter
            pixelSize: Theme.textMd
            text: visible ? drag.pane.calendars.dropText(drag.calendarRow) : ""
            marks: visible ? drag.pane.calendars.dropMarks(drag.calendarRow) : ""
        }
    }

    Accessible.ignored: true
}
