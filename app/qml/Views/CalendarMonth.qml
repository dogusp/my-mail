pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The month (DESIGN §3.27, §3.44): five or six weeks that fill the height. Under a day's number stand bars for what lasts all day
// and a line for each event; in a narrow window marks take their place. The layout is the core's.
//
// It is one Tab stop, as the views with hours are.
T.Control {
    id: month

    required property var calendar
    // It is the view that is open: only then are its days and events made.
    property bool live: true

    // Events can be opened, made and changed here.
    property bool editable: true
    readonly property int weekCount: Math.max(1, Math.ceil(calendar.days.length / 7))
    readonly property bool numbered: calendar.weeks.length > 0
    readonly property real daysX: numbered ? Theme.monthWeekWidth : 0
    readonly property real daysWidth: Math.max(0, width - daysX)
    readonly property real namesHeight: Theme.weekdayHeight
    readonly property real weeksHeight: Math.max(0, height - namesHeight)
    readonly property real numberHeight: Theme.allDayRow

    function dayX(day: int): real {
        return Math.round(day * daysWidth / 7)
    }
    function weekY(week: int): real {
        return Math.round(week * weeksHeight / weekCount)
    }

    // So many lines have room under a number.
    readonly property int roomLines: Math.max(1, Math.floor((weeksHeight / weekCount - numberHeight) / Theme.monthRow))

    // In a narrow month.
    readonly property int markStep: Theme.eventMark + Theme.eventMarkGap
    readonly property int markRow: Theme.textSmLine
    // Without room for a second row of them, fewer stand there, and "+2" behind them. The core counts for a number of one digit.
    readonly property bool marksWrap: weeksHeight / weekCount - numberHeight - 2 * (Theme.monthMarkLine + Theme.space2) >= 2 * markRow
    readonly property int roomMarks: marksWrap ? 4 : Math.max(1,
        Math.floor((daysWidth / 7 - Theme.space6 - Theme.borderWidth - moreSize.advanceWidth - 2 * Theme.space4) / markStep))
    readonly property int marksBeside: Math.max(1, Math.floor((daysWidth / 7 - Theme.space6 - Theme.eventMark) / markStep) + 1)

    padding: 0
    focusPolicy: Qt.StrongFocus

    TextMetrics {
        id: moreSize

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        font.weight: Theme.weightMedium
        text: "+8"
    }

    contentItem: Item {
        Rectangle {
            anchors.fill: parent
            color: Theme.window
        }

        Repeater {
            model: month.calendar.days.slice(0, 7)

            Text {
                required property int index
                required property var modelData

                objectName: "monthWeekday" + index
                x: month.daysX + month.dayX(index) + Theme.space8
                width: Math.max(0, month.daysWidth / 7 - Theme.space8)
                height: month.namesHeight
                verticalAlignment: Text.AlignVCenter
                text: modelData.weekday
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: Theme.muted
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }

        Item {
            id: weeks

            objectName: "monthWeeks"
            y: month.namesHeight
            width: parent.width
            height: month.weeksHeight
            clip: true

            Repeater {
                model: month.calendar.weeks

                Text {
                    required property int index
                    required property string modelData

                    objectName: "monthWeekNumber" + index
                    y: month.weekY(index)
                    width: Theme.monthWeekWidth
                    height: month.numberHeight
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    text: modelData
                    textFormat: Text.PlainText
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textXs
                    color: Theme.muted
                    Accessible.name: "Week " + modelData
                }
            }

            Repeater {
                id: dayRepeater

                model: month.live ? month.calendar.days : []

                Rectangle {
                    id: cell

                    required property int index
                    required property var modelData
                    readonly property int week: Math.floor(index / 7)
                    readonly property bool chosen: index === month.calendar.cursorDay

                    objectName: "monthDay" + index
                    x: month.daysX + month.dayX(index % 7)
                    y: month.weekY(week)
                    width: month.dayX(index % 7 + 1) - month.dayX(index % 7)
                    height: month.weekY(week + 1) - y
                    color: modelData.work && !modelData.outside ? Theme.pane : Theme.window

                    Rectangle {
                        width: parent.width
                        height: Theme.borderWidth
                        color: Theme.border
                    }
                    Rectangle {
                        width: Theme.borderWidth
                        height: parent.height
                        color: Theme.border
                    }
                    Rectangle {
                        objectName: "todayLine"
                        visible: cell.modelData.today
                        width: parent.width
                        height: Theme.nowLineHeight
                        color: Theme.accent
                    }

                    MouseArea {
                        objectName: "monthDayPress"
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                        onClicked: (mouse) => {
                            month.takeByPointer()
                            if (mouse.button === Qt.RightButton) {
                                month.calendar.chooseDay(cell.index)
                                if (month.editable)
                                    month.menuRequested(-1, cell, Qt.point(mouse.x, mouse.y), false)
                            } else {
                                month.calendar.pressDay(cell.index)
                            }
                        }
                    }

                    Text {
                        id: number

                        objectName: "monthNumber"
                        x: Theme.space8
                        // "30 Nov" in large letters gets as small as its day needs.
                        width: Math.min(Math.ceil(numberSize.advanceWidth), cell.width - x - Theme.space2)
                        height: month.numberHeight
                        verticalAlignment: Text.AlignVCenter
                        fontSizeMode: Text.HorizontalFit
                        minimumPixelSize: Theme.textXs
                        text: cell.modelData.label
                        textFormat: Text.PlainText
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textMd
                        font.weight: cell.modelData.today ? Theme.weightSemiBold : Theme.weightMedium
                        font.underline: numberPress.containsMouse
                        color: cell.modelData.today ? Theme.accent
                             : cell.modelData.outside ? Theme.muted : Theme.text
                        Accessible.ignored: true

                        TextMetrics {
                            id: numberSize

                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.textMd
                            font.weight: number.font.weight
                            text: number.text
                        }
                        MouseArea {
                            id: numberPress

                            objectName: "monthNumberPress"
                            anchors.fill: parent
                            anchors.leftMargin: -Theme.space8
                            anchors.rightMargin: -Theme.space8
                            hoverEnabled: true
                            enabled: !month.calendar.marks
                            onClicked: {
                                month.takeByPointer()
                                month.calendar.openDay(cell.index)
                            }
                        }
                    }

                    FocusRing {
                        z: 1
                        shown: cell.chosen && month.visualFocus
                        inside: true
                        targetRadius: 0
                    }

                    Accessible.role: Accessible.Cell
                    Accessible.name: chosen && month.calendar.cursorSpoken.length > 0 ? month.calendar.cursorSpoken
                                                                                      : modelData.spoken
                    Accessible.selectable: true
                    Accessible.selected: chosen
                    Accessible.focusable: true
                    Accessible.focused: chosen && month.activeFocus
                    Accessible.onPressAction: month.calendar.pressDay(index)
                }
            }

            Repeater {
                id: pieces

                model: month.live ? month.calendar : null

                CalendarPlace {
                    id: place

                    readonly property bool isStrip: piece === "mark-bar"
                    // The marks go on in a second row, and "+2" does when it has no room behind them.
                    readonly property int markRow: Math.floor(column / month.marksBeside) + (pushed ? 1 : 0)
                    readonly property int markColumn: pushed ? 0 : column % month.marksBeside
                    readonly property bool pushed: month.calendar.marks && piece === "more"
                        && Theme.space6 + column % month.marksBeside * month.markStep + implicitWidth > room
                    readonly property real lineY: month.weekY(week) + month.numberHeight
                    readonly property real room: month.dayX(day + days) - month.dayX(day)

                    x: month.daysX + month.dayX(day) + Theme.borderWidth
                       + (month.calendar.marks ? (isStrip ? 0 : Theme.space6 + markColumn * month.markStep) : Theme.borderWidth)
                    y: lineY + (month.calendar.marks ? lane * (Theme.monthMarkLine + Theme.space2) + markRow * month.markRow
                                                     : lane * Theme.monthRow)
                    width: month.calendar.marks && !isStrip ? implicitWidth : Math.max(0, room - Theme.eventGap)
                    height: month.calendar.marks ? month.markRow : Theme.monthRow - Theme.space2
                    sourceComponent: piece === "mark" ? sign : piece === "mark-bar" ? strip
                                   : piece === "more" ? more : line

                    Component {
                        id: line

                        CalendarEvent {
                            objectName: "calendarEvent" + place.index
                            piece: place
                            form: place.piece === "bar" ? CalendarEvent.Bar : CalendarEvent.Line
                            listFocused: month.activeFocus
                            host: month
                            onPressed: month.openPiece(place.index)
                            onDoubleClicked: if (month.editable) month.calendar.openWindow(place.index)
                        }
                    }
                    Component {
                        id: more

                        CalendarMore {
                            objectName: "calendarMore" + place.index
                            piece: place
                            listFocused: month.activeFocus
                            onPressed: month.openPiece(place.index)
                        }
                    }
                    // Of a narrow month: the day says what it has, so these are not read.
                    Component {
                        id: sign

                        Item {
                            implicitWidth: Theme.eventMark

                            CalendarMark {
                                anchors.verticalCenter: parent.verticalCenter
                                objectName: "calendarSign" + place.index
                                shape: place.shape
                                colour: place.colour
                            }
                        }
                    }
                    Component {
                        id: strip

                        Item {
                            Rectangle {
                                objectName: "calendarStrip" + place.index
                                width: parent.width + Theme.eventGap
                                height: Theme.monthMarkLine
                                color: Theme.calendarColour(place.colour)
                            }
                        }
                    }
                }
            }
        }

        Label {
            objectName: "calendarEmpty"
            visible: text.length > 0
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            anchors.margins: Theme.space8
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: month.calendar.emptyText
            elide: Text.ElideRight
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

    function placeOf(row: int): Item {
        return pieces.itemAt(row)
    }

    // --- An event is moved, named, or its menu opened (§3.29) ---

    // Over everything where events can go. `null` is not connected: it waits for the core to move events.
    property CalendarDrag drag: null

    signal menuRequested(int row, Item item, var at, bool byKeyboard)

    function grab(row: int, atEnd: bool, point: point) {
        takeByPointer()
        month.drag?.begin(month, row, atEnd, point)
    }
    function pullTo(point: point, fine: bool) {
        month.drag?.follow(point, fine)
    }
    function letGo() {
        month.drag?.drop()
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
            if (item === month)
                return true
        }
        return false
    }
    function keysBack(mine: bool) {
        if (mine && calendar.editProblem.length === 0)
            forceActiveFocus(Qt.TabFocusReason)
    }

    // The day under a point of the window. A drag in the month keeps the time (§3.29).
    function timeAt(point: point): var {
        const at = weeks.mapFromItem(null, point.x, point.y)
        const column = Math.max(0, Math.min(6, Math.floor((at.x - daysX) * 7 / Math.max(1, daysWidth))))
        const week = Math.max(0, Math.min(weekCount - 1, Math.floor(at.y * weekCount / Math.max(1, weeksHeight))))
        return { day: week * 7 + column, minute: 0 }
    }
    function scrollNear(point: point, seconds: real): bool {
        return false
    }
    // The item of a row, or of the day the keys are on.
    function itemOf(row: int): Item {
        return row >= 0 ? pieces.itemAt(row) : dayRepeater.itemAt(calendar.cursorDay)
    }

    // Tab is asked for here before the screen hears of it: while something is held it waits like the other keys.
    Keys.onTabPressed: (event) => event.accepted = calendar.dragging
    Keys.onBacktabPressed: (event) => event.accepted = calendar.dragging

    Accessible.role: Accessible.Table
    Accessible.name: calendar.titleText
}
