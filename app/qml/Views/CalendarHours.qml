pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Day, Work week and Week (DESIGN §3.27): the days beside each other, what lasts all day over them, and the hours under it. What
// stands where comes from the core in minutes, columns and rows (`calendar`); here it becomes pixels.
//
// The whole is one Tab stop: the keys go to the core, which knows the next stop.
T.Control {
    id: hours

    required property var calendar
    // It is the view that is open: only then are its events made.
    property bool live: true
    // The menu of an event, its quick look and the like open beside this.
    readonly property Item cursorItem: cursor

    // Events can be opened, made and changed here.
    property bool editable: true
    // How much of the day is on the screen.
    readonly property int screenMinutes: Math.round(body.height * 60 / hourHeight)
    readonly property int dayCount: Math.max(1, calendar.days.length)
    readonly property bool secondZone: calendar.secondHours.length > 0
    readonly property real namesWidth: Math.max(Theme.hoursWidth, Math.ceil(timeMetrics.advanceWidth) + Theme.space12)
    readonly property real hoursX: secondZone ? namesWidth : 0
    readonly property real daysX: hoursX + namesWidth
    readonly property real daysWidth: Math.max(0, width - daysX)
    readonly property real hourHeight: Theme.scaled(calendar.hourHeight)

    function minuteY(minute: real): real {
        return minute * hourHeight / 60
    }
    function dayX(day: int): real {
        return Math.round(day * daysWidth / dayCount)
    }
    // From one day to another, without the room that stays free at the right of the last.
    function daysSpan(first: int, count: int): real {
        return dayX(first + count) - dayX(first) - Theme.eventGap
    }

    // What "+2" takes beside the events, over the room that is free otherwise.
    readonly property real moreRoom: Theme.space28 + Theme.space2 - Theme.eventGap

    // What has room. The core says how many days there are then.
    readonly property int roomDays: Math.max(1, Math.floor(daysWidth / Theme.dayMinWidth))
    // So many events stand beside each other, none under its least width, not even when "+2" stands there too.
    readonly property int roomColumns: Math.max(1, Math.min(3, Math.floor((daysWidth / dayCount - Theme.eventGap - moreRoom)
                                                                          / (Theme.eventMinWidth + Theme.space2))))

    padding: 0
    focusPolicy: Qt.StrongFocus

    TextMetrics {
        id: timeMetrics

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        font.weight: Theme.weightSemiBold
        font.features: { "tnum": 1 }
        text: hours.calendar.widestTime
    }

    contentItem: Item {
        // --- The days and what lasts all day ---
        Item {
            id: head

            objectName: "calendarHead"
            width: parent.width
            height: Theme.dayHeaderHeight + bars.height + Theme.borderWidth

            Rectangle {
                anchors.fill: parent
                color: Theme.window
            }

            Repeater {
                model: hours.calendar.days

                Item {
                    id: heading

                    required property int index
                    required property var modelData

                    objectName: "calendarDay" + index
                    x: hours.daysX + hours.dayX(index)
                    width: hours.dayX(index + 1) - hours.dayX(index)
                    height: head.height

                    Rectangle {
                        width: Theme.borderWidth
                        height: parent.height
                        color: Theme.border
                    }
                    Rectangle {
                        objectName: "todayLine"
                        visible: heading.modelData.today
                        width: parent.width
                        height: Theme.nowLineHeight
                        color: Theme.accent
                    }
                    Text {
                        id: number

                        objectName: "dayNumber"
                        x: Theme.space10
                        height: Theme.dayHeaderHeight
                        verticalAlignment: Text.AlignVCenter
                        text: heading.modelData.number
                        textFormat: Text.PlainText
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.title
                        font.weight: Theme.weightSemiBold
                        color: heading.modelData.today ? Theme.accent : Theme.text
                        Accessible.ignored: true
                    }
                    Text {
                        objectName: "dayName"
                        anchors.baseline: number.baseline
                        x: number.x + number.width + Theme.space6
                        width: Math.max(0, parent.width - x - Theme.space4)
                        text: heading.modelData.weekday
                        textFormat: Text.PlainText
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textMd
                        color: heading.modelData.today ? Theme.accent : Theme.muted
                        elide: Text.ElideRight
                        Accessible.ignored: true
                    }

                    Accessible.role: Accessible.ColumnHeader
                    Accessible.name: modelData.spoken
                }
            }

            // The names of the places, where there are two clocks.
            component ZoneName: Text {
                width: hours.namesWidth - Theme.space6
                height: Theme.dayHeaderHeight - Theme.space4
                horizontalAlignment: Text.AlignRight
                verticalAlignment: Text.AlignBottom
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textXs
                color: Theme.muted
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
            }
            ZoneName {
                objectName: "zoneThere"
                visible: hours.secondZone
                text: hours.calendar.zoneThere
            }
            ZoneName {
                objectName: "zoneHere"
                visible: hours.secondZone
                x: hours.hoursX
                text: hours.calendar.zoneHere
            }

            Text {
                objectName: "allDayName"
                x: hours.hoursX
                y: Theme.dayHeaderHeight
                width: hours.namesWidth - Theme.space6
                height: Theme.allDayRow
                horizontalAlignment: Text.AlignRight
                verticalAlignment: Text.AlignVCenter
                text: "All day"
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: Theme.muted
                fontSizeMode: Text.HorizontalFit
                minimumPixelSize: Theme.textXs
                Accessible.ignored: true
            }

            Item {
                id: bars

                objectName: "calendarBars"
                x: hours.daysX
                y: Theme.dayHeaderHeight
                width: hours.daysWidth
                height: Math.max(1, hours.calendar.lanes) * Theme.allDayRow + Theme.space4

                Repeater {
                    id: barRepeater

                    model: hours.live ? hours.calendar : null

                    CalendarPlace {
                        id: overPlace

                        active: piece === "bar"
                        x: hours.dayX(day) + Theme.borderWidth
                        y: lane * Theme.allDayRow
                        width: Math.max(0, hours.daysSpan(day, days))
                        height: Theme.allDayRow - Theme.space2
                        sourceComponent: CalendarEvent {
                            objectName: "calendarEvent" + overPlace.index
                            piece: overPlace
                            form: CalendarEvent.Bar
                            listFocused: hours.activeFocus
                            host: hours
                            onPressed: hours.openPiece(overPlace.index)
                            onDoubleClicked: if (hours.editable) hours.calendar.openWindow(overPlace.index)
                        }
                    }
                }
                Repeater {
                    id: moreBarsRepeater

                    model: hours.live ? hours.calendar : null

                    CalendarPlace {
                        id: moreBars

                        active: piece === "more-bars"
                        x: hours.dayX(day) + Theme.borderWidth
                        y: lane * Theme.allDayRow
                        width: Math.max(0, hours.daysSpan(day, 1))
                        height: Theme.allDayRow - Theme.space2
                        sourceComponent: CalendarMore {
                            objectName: "calendarMore" + moreBars.index
                            piece: moreBars
                            listFocused: hours.activeFocus
                            onPressed: hours.openPiece(moreBars.index)
                        }
                    }
                }

                Label {
                    objectName: "calendarEmpty"
                    visible: text.length > 0
                    x: Theme.space10
                    width: Math.max(0, parent.width - 2 * x)
                    height: Theme.allDayRow
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: hours.calendar.emptyText
                    elide: Text.ElideRight
                }
            }

            Rectangle {
                y: parent.height - height
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
        }

        // --- The hours ---
        Flickable {
            id: body

            objectName: "calendarBody"
            y: head.height
            width: parent.width
            height: Math.max(0, parent.height - y)
            contentWidth: width
            contentHeight: 24 * hours.hourHeight
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton

            readonly property real end: Math.max(0, contentHeight - height)

            // The hours grow and shrink around what one was looking at.
            property real lastHeight: 0
            onContentHeightChanged: {
                // `end` follows only after this.
                if (lastHeight > 0 && contentHeight > 0)
                    contentY = Math.max(0, Math.min(contentHeight - height, contentY * contentHeight / lastHeight))
                lastHeight = contentHeight
            }

            // Puts a time a third from the top, or at the top.
            function place(minute: int, atThird: bool) {
                const y = hours.minuteY(minute) - (atThird ? height * Theme.nowLinePlace : 0)
                contentY = Math.max(0, Math.min(end, Math.round(y)))
            }
            function show(top: real, bottom: real) {
                const margin = hours.hourHeight / 2
                if (top - margin < contentY)
                    contentY = Math.max(0, top - margin)
                else if (bottom + margin > contentY + height)
                    contentY = Math.min(end, Math.min(top - margin, bottom + margin - height))
            }

            T.ScrollBar.vertical: ScrollBar {
                objectName: "calendarScrollBar"
            }

            Rectangle {
                width: body.contentWidth
                height: body.contentHeight
                color: Theme.window
            }

            // The work hours of the days one works on.
            Repeater {
                model: hours.calendar.days

                Item {
                    id: column

                    required property int index
                    required property var modelData
                    readonly property bool changes: modelData.clockUntil > 0

                    x: hours.daysX + hours.dayX(index)
                    width: hours.dayX(index + 1) - hours.dayX(index)
                    height: body.contentHeight

                    Rectangle {
                        objectName: "workHours" + column.index
                        visible: column.modelData.work
                        y: hours.minuteY(hours.calendar.workFrom)
                        width: parent.width
                        height: hours.minuteY(hours.calendar.workUntil) - y
                        color: Theme.pane

                        // Both grounds are one in a contrast theme (§3.45). At the right, where no event stands.
                        Rectangle {
                            objectName: "workHoursEdge" + column.index
                            visible: Theme.contrast
                            anchors.right: parent.right
                            width: Theme.contrastFrame
                            height: parent.height
                            color: Theme.border
                        }
                    }
                    Rectangle {
                        objectName: "clockChange" + column.index
                        visible: column.changes
                        y: hours.minuteY(column.modelData.clockFrom)
                        width: parent.width
                        height: hours.minuteY(column.modelData.clockUntil) - y
                        color: Theme.window

                        Label {
                            anchors.fill: parent
                            anchors.leftMargin: Theme.space8
                            anchors.rightMargin: Theme.eventGap
                            textStyle: Label.Sm
                            tone: Label.Muted
                            text: column.modelData.clockText
                            elide: Text.ElideRight
                            // Its day's heading says it.
                            Accessible.ignored: true
                        }
                    }
                }
            }

            Repeater {
                model: 23

                Rectangle {
                    required property int index

                    x: hours.daysX
                    y: Math.round(hours.minuteY((index + 1) * 60))
                    width: hours.daysWidth
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }
            Repeater {
                model: hours.dayCount

                Rectangle {
                    required property int index

                    x: hours.daysX + hours.dayX(index)
                    width: Theme.borderWidth
                    height: body.contentHeight
                    color: Theme.border
                }
            }

            component HourName: Text {
                required property int index
                required property string modelData
                readonly property real middle: hours.minuteY(index * 60)

                y: Math.round(middle - height / 2)
                width: hours.namesWidth - Theme.space6
                horizontalAlignment: Text.AlignRight
                text: modelData
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.features: { "tnum": 1 }
                color: Theme.muted
                Accessible.ignored: true
            }
            Repeater {
                model: hours.calendar.hours

                HourName {
                    objectName: "hourName" + index
                    x: hours.hoursX
                    // Midnight is the edge; and the present takes the place of an hour it would cover.
                    visible: index > 0 && !(nowText.visible && Math.abs(middle - nowLine.middle) < nowText.height)
                }
            }
            Repeater {
                model: hours.calendar.secondHours

                HourName {
                    objectName: "secondHourName" + index
                    visible: index > 0
                }
            }

            // Free time, by a click or by pulling over it.
            MouseArea {
                id: freeRoom

                objectName: "calendarFreeRoom"
                x: hours.daysX
                width: hours.daysWidth
                height: body.contentHeight
                preventStealing: true
                acceptedButtons: Qt.LeftButton | Qt.RightButton

                function dayAt(x: real): int {
                    const found = Math.floor(x * hours.dayCount / Math.max(1, width))
                    return Math.max(0, Math.min(hours.dayCount - 1, found))
                }
                function minuteAt(y: real): int {
                    return Math.max(0, Math.min(1440, Math.floor(y * 60 / hours.hourHeight)))
                }

                onPressed: (mouse) => {
                    hours.takeByPointer()
                    hours.calendar.pressTime(dayAt(mouse.x), minuteAt(mouse.y))
                    if (hours.editable && mouse.button === Qt.RightButton)
                        hours.menuRequested(-1, freeRoom, Qt.point(mouse.x, mouse.y), false)
                }
                onPositionChanged: (mouse) => {
                    if (mouse.buttons & Qt.LeftButton)
                        hours.calendar.pullTime(dayAt(mouse.x), minuteAt(mouse.y))
                }
                // A click of the other button only chooses the time for its menu.
                onReleased: (mouse) => {
                    if (mouse.button === Qt.RightButton)
                        hours.calendar.letGoTime()
                    else
                        hours.calendar.releaseTime()
                }
                onCanceled: hours.calendar.letGoTime()
            }

            // The free time the keys are on, or that is pulled over.
            Rectangle {
                id: cursor

                objectName: "calendarCursor"
                readonly property int day: hours.calendar.cursorDay

                visible: day >= 0 && hours.calendar.state === "ready" && (hours.activeFocus || freeRoom.pressed)
                x: hours.daysX + hours.dayX(Math.max(0, day)) + Theme.borderWidth
                y: hours.minuteY(hours.calendar.cursorFrom)
                width: Math.max(0, hours.daysSpan(Math.max(0, day), 1))
                height: hours.minuteY(hours.calendar.cursorUntil) - y
                radius: Theme.eventRadius
                color: Theme.selection
                border.width: Theme.contrast ? Theme.contrastFrame : 0
                border.color: Theme.accentFill

                FocusRing {
                    shown: hours.visualFocus
                    inside: true
                    targetRadius: Theme.eventRadius
                }

                Accessible.role: Accessible.Cell
                Accessible.name: hours.calendar.cursorSpoken
                Accessible.focusable: true
                Accessible.focused: visible && hours.activeFocus
                Accessible.onPressAction: hours.calendar.openChosen()
            }

            Item {
                id: blocks

                objectName: "calendarBlocks"
                x: hours.daysX
                width: hours.daysWidth
                height: body.contentHeight

                Repeater {
                    id: blockRepeater

                    model: hours.live ? hours.calendar : null

                    CalendarPlace {
                        id: place

                        readonly property real slice: (hours.daysSpan(day, 1) - (crowded ? hours.moreRoom : 0)) / Math.max(1, columns)

                        active: piece === "block"
                        x: hours.dayX(day) + Theme.borderWidth + Math.round(column * slice)
                        y: hours.minuteY(topMinute) + Theme.borderWidth
                        // Beside each other they have a gap of 2.
                        width: Math.max(0, Math.round((column + wide) * slice) - Math.round(column * slice)
                                           - (column + wide < columns ? Theme.space2 : 0))
                        height: hours.minuteY(bottomMinute - topMinute) - Theme.space2
                        sourceComponent: CalendarEvent {
                            objectName: "calendarEvent" + place.index
                            piece: place
                            trueTop: hours.minuteY(place.from - place.topMinute)
                            trueHeight: Math.min(height - trueTop,
                                                 hours.minuteY(place.until - place.from))
                            listFocused: hours.activeFocus
                            host: hours
                            onPressed: hours.openPiece(place.index)
                            onDoubleClicked: if (hours.editable) hours.calendar.openWindow(place.index)
                        }
                    }
                }

                // "+2" at the right edge of its day, over the room that is free otherwise.
                Repeater {
                    id: moreRepeater

                    model: hours.live ? hours.calendar : null

                    CalendarPlace {
                        id: morePlace

                        active: piece === "more"
                        x: hours.dayX(day + 1) - width
                        y: hours.minuteY(topMinute) + Theme.borderWidth
                        width: Theme.space28
                        height: hours.minuteY(bottomMinute - topMinute) - Theme.space2
                        sourceComponent: CalendarMore {
                            objectName: "calendarMore" + morePlace.index
                            piece: morePlace
                            framed: true
                            listFocused: hours.activeFocus
                            onPressed: hours.openPiece(morePlace.index)
                        }
                    }
                }
            }

            // Now.
            Rectangle {
                id: nowLine

                objectName: "calendarNow"
                readonly property real middle: hours.minuteY(hours.calendar.nowMinute)

                visible: hours.calendar.nowDay >= 0
                x: hours.daysX + hours.dayX(Math.max(0, hours.calendar.nowDay))
                y: Math.round(middle - height / 2)
                width: hours.dayX(Math.max(0, hours.calendar.nowDay) + 1) - hours.dayX(Math.max(0, hours.calendar.nowDay))
                height: Theme.nowLineHeight
                color: Theme.accent
                Accessible.ignored: true
            }
            Text {
                id: nowText

                objectName: "calendarNowText"
                visible: nowLine.visible
                x: hours.hoursX
                y: Math.max(0, Math.min(body.contentHeight - height, Math.round(nowLine.middle - height / 2)))
                width: hours.namesWidth - Theme.space6
                horizontalAlignment: Text.AlignRight
                text: hours.calendar.nowText
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: Theme.weightSemiBold
                font.features: { "tnum": 1 }
                color: Theme.accent
                Accessible.role: Accessible.StaticText
                Accessible.name: "Now, " + text
            }

            // The first load: grey blocks where events will be. They never move.
            Repeater {
                model: hours.calendar.state === "loading" ? hours.dayCount : 0

                Rectangle {
                    required property int index

                    objectName: "calendarWaiting" + index
                    x: hours.daysX + hours.dayX(index) + Theme.borderWidth
                    // Here and there in the work day, never in a row.
                    y: hours.minuteY(hours.calendar.workFrom + 60 + (index * 3) % 5 * 60)
                    width: Math.max(0, hours.daysSpan(index, 1))
                    height: hours.minuteY(index % 2 === 0 ? 60 : 90)
                    radius: Theme.eventRadius
                    color: Theme.selectionInactive
                    border.width: Theme.contrast ? Theme.borderWidth : 0
                    border.color: Theme.border
                    Accessible.ignored: true
                }
            }
        }
    }

    function takeByPointer() {
        // What the keys hold goes back when the pointer does something else.
        if (calendar.dragging)
            calendar.putBack()
        forceActiveFocus(Qt.MouseFocusReason)
        focusReason = Qt.MouseFocusReason
    }
    function openPiece(row: int) {
        takeByPointer()
        calendar.open(row)
    }
    function reveal(minute: int, atThird: bool) {
        body.place(minute, atThird)
    }

    // The "+2" or "2 more" of a row.
    function placeOf(row: int): Item {
        const among = moreRepeater.itemAt(row) as CalendarPlace
        return among?.item ? among : moreBarsRepeater.itemAt(row)
    }

    // What the keys come to is seen.
    function showCursor() {
        if (calendar.cursorDay >= 0) {
            body.show(minuteY(calendar.cursorFrom), minuteY(calendar.cursorUntil))
            return
        }
        const row = calendar.currentRow
        if (row >= 0 && ["block", "more"].includes(calendar.pieceAt(row)))
            body.show(minuteY(calendar.topAt(row)), minuteY(calendar.bottomAt(row)))
    }

    // --- An event is moved, named, or its menu opened (§3.29) ---

    // Over everything where events can go. `null` is not connected: it waits for the core to move events.
    property CalendarDrag drag: null

    signal menuRequested(int row, Item item, var at, bool byKeyboard)

    function grab(row: int, atEnd: bool, point: point) {
        takeByPointer()
        hours.drag?.begin(hours, row, atEnd, point)
    }
    function pullTo(point: point, fine: bool) {
        hours.drag?.follow(point, fine)
    }
    function letGo() {
        hours.drag?.drop()
    }
    function menuAt(row: int, item: Item, point: point) {
        takeByPointer()
        if (editable)
            menuRequested(row, item, point, false)
    }
    function named(text: string) {
        const mine = holdsKeys()
        calendar.acceptTitle(text)
        keysBack(mine)
    }
    function namingCancelled() {
        const mine = holdsKeys()
        calendar.cancelTitle()
        keysBack(mine)
    }
    // The field goes as soon as its title is taken, so this is asked before. It is false when the user went elsewhere.
    function holdsKeys(): bool {
        for (let item = Window.activeFocusItem; item; item = item.parent) {
            if (item === hours)
                return true
        }
        return false
    }
    function keysBack(mine: bool) {
        if (mine && calendar.editProblem.length === 0)
            forceActiveFocus(Qt.TabFocusReason)
    }

    // The day and the minute under a point of the window, held inside the view.
    function timeAt(point: point): var {
        const at = freeRoom.mapFromItem(null, point.x, point.y)
        return { day: freeRoom.dayAt(at.x), minute: freeRoom.minuteAt(at.y) }
    }
    // The hours go on under what is held near their edge; whether they did.
    function scrollNear(point: point, seconds: real): bool {
        const y = body.mapFromItem(null, point.x, point.y).y
        const edge = hourHeight / 2
        const over = y < edge ? y - edge : y > body.height - edge ? y - body.height + edge : 0
        const before = body.contentY
        body.contentY = Math.max(0, Math.min(body.end, before + Math.max(-1, Math.min(1, over / edge)) * Theme.dragScroll * seconds))
        return body.contentY !== before
    }

    // The item of a row, whatever it is.
    function itemOf(row: int): Item {
        for (const among of [blockRepeater, barRepeater, moreRepeater, moreBarsRepeater]) {
            const found = among.itemAt(row) as CalendarPlace
            if (found?.item)
                return found
        }
        return cursor.visible ? cursor : null
    }

    Connections {
        target: hours.calendar

        function onKeyMoved() {
            if (hours.visible)
                hours.showCursor()
        }
        function onRevealRequested(minute: int, atThird: bool) {
            // Its height is known once it is laid out.
            Qt.callLater(hours.reveal, minute, atThird)
        }
    }

    // Tab is asked for here before the screen hears of it: while something is held it waits like the other keys.
    Keys.onTabPressed: (event) => event.accepted = calendar.dragging
    Keys.onBacktabPressed: (event) => event.accepted = calendar.dragging

    Accessible.role: Accessible.Table
    Accessible.name: calendar.titleText
}
