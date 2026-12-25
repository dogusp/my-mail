pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import MyMail

// An event in the calendar's views (DESIGN §3.27, "An event in the grid"): among the hours (`Block`), across its days (`Bar`) or as
// a line of a month (`Line`). The colour says whose it is and the form how its time is meant; what a screen reader hears is
// the core's sentence.
Item {
    id: event

    enum Form {
        Block,
        Bar,
        Line
    }

    // The row of the core's model (`CalendarPiece`).
    required property var piece
    property int form: CalendarEvent.Block
    // Its true time, from the top of the room it takes.
    property real trueTop: 0
    property real trueHeight: height
    // The view has the keyboard.
    property bool listFocused: false

    // The view it stands in, if one can do more with it there than open it: `grab(row, atEnd, point)`, `pullTo(point, fine)`,
    // `letGo()`, `menuAt(row, item, point)`, `calendar`.
    property var host: null

    signal pressed()
    signal doubleClicked()

    readonly property bool movable: host !== null && piece.movable.length > 0
    // One that goes has no row any more, as nothing that is named has none.
    readonly property bool naming: host !== null && piece.index >= 0 && host.calendar.editRow === piece.index

    readonly property string meaning: piece.meaning
    readonly property bool isLine: form === CalendarEvent.Line
    readonly property bool tall: form === CalendarEvent.Block && height >= Theme.eventTall
    readonly property bool dashed: meaning === "not-answered" || meaning === "draft"
    readonly property bool outlined: ["free", "elsewhere", "cancelled"].includes(meaning)
    readonly property bool striped: meaning === "maybe"
    // In a contrast theme (§3.45) there are no fills to tell events by: what is filled has a stronger frame, "maybe" its stripes at the
    // left only, where no words stand, and the chosen one is the system's.
    readonly property bool lit: Theme.contrast && piece.current
    readonly property color shade: lit ? Theme.accentOn : Theme.calendarColour(piece.colour)
    readonly property real tint: Theme.eventTint * (piece.over ? Theme.eventTintOver : 1)
    readonly property color fill: Theme.mix(Theme.pane, shade, tint)
    // Cut off where it goes on over the edge of what is shown.
    readonly property bool cutAtStart: piece.fromEarlier
    readonly property bool cutAtEnd: piece.goesOn
    readonly property real startRadius: cutAtStart ? 0 : Theme.eventRadius
    readonly property real endRadius: cutAtEnd ? 0 : Theme.eventRadius
    readonly property bool across: form !== CalendarEvent.Block

    Rectangle {
        id: ground

        objectName: "eventGround"
        anchors.fill: parent
        visible: !event.isLine || event.lit
        topLeftRadius: event.startRadius
        topRightRadius: event.across ? event.endRadius : event.startRadius
        bottomLeftRadius: event.across ? event.startRadius : event.endRadius
        bottomRightRadius: event.endRadius
        color: event.lit ? Theme.accentFill : event.dashed || event.outlined ? Theme.pane : event.fill
        border.width: event.isLine || event.dashed ? 0 : event.outlined ? Theme.borderWidth : Theme.contrast ? Theme.contrastFrame : 0
        border.color: event.shade
    }

    Loader {
        width: event.striped && Theme.contrast ? Theme.space6 : parent.width
        height: parent.height
        active: !event.isLine && (event.striped || event.dashed)
        sourceComponent: Shape {
            id: outline

            objectName: event.striped ? "eventStripes" : "eventDashes"

            ShapePath {
                strokeWidth: event.striped ? -1 : Theme.borderWidth
                strokeColor: event.meaning === "draft" && !event.lit ? Theme.muted : event.shade
                strokeStyle: ShapePath.DashLine
                dashPattern: [Theme.eventDash, Theme.eventDash]
                fillColor: Theme.none
                fillGradient: event.striped ? stripes : null

                PathRectangle {
                    readonly property real inset: event.striped ? 0 : Theme.borderWidth / 2

                    x: inset
                    y: inset
                    width: Math.max(0, outline.width - 2 * inset)
                    height: Math.max(0, outline.height - 2 * inset)
                    radius: Theme.eventRadius
                }
            }

            LinearGradient {
                id: stripes

                readonly property color first: Theme.contrast ? event.shade : event.fill
                readonly property color second: event.lit ? Theme.accentFill
                                              : Theme.mix(Theme.pane, event.shade, event.tint * Theme.eventTintStripe)
                // One stripe of each, measured along the slope.
                readonly property real reach: 2 * Theme.eventStripe * Math.SQRT1_2

                spread: ShapeGradient.RepeatSpread
                x1: 0
                y1: 0
                x2: reach
                y2: reach

                GradientStop { position: 0; color: stripes.first }
                GradientStop { position: 0.5; color: stripes.first }
                GradientStop { position: 0.501; color: stripes.second }
                GradientStop { position: 1; color: stripes.second }
            }
        }
    }

    Rectangle {
        objectName: "eventBar"
        visible: !event.isLine && !event.dashed && !(event.across && event.cutAtStart) && !(event.striped && Theme.contrast)
        y: event.trueTop
        width: Theme.eventBar
        height: Math.max(Theme.eventBar, event.trueHeight)
        topLeftRadius: event.trueTop > 0 ? 0 : ground.topLeftRadius
        bottomLeftRadius: event.trueTop + event.trueHeight < event.height ? 0 : ground.bottomLeftRadius
        color: event.shade
    }

    Rectangle {
        objectName: "eventHover"
        anchors.fill: parent
        radius: Theme.eventRadius
        visible: press.containsMouse
        color: press.pressed ? Theme.press : Theme.hover
    }

    CalendarMark {
        id: mark

        objectName: "eventMark"
        x: event.isLine ? Theme.space4 : Theme.space8
        anchors.verticalCenter: title.top
        anchors.verticalCenterOffset: title.firstMiddle
        shape: event.piece.shape
        colour: event.piece.colour
        onAccent: event.lit
    }

    Row {
        id: signs

        objectName: "eventSigns"
        anchors.right: parent.right
        anchors.rightMargin: Theme.eventMarkGap
        anchors.verticalCenter: title.top
        anchors.verticalCenterOffset: title.firstMiddle
        // They say it in the event's window as well: where there is no room the title comes first.
        visible: event.width >= Theme.scaled(Theme.eventMinWidth)
        spacing: Theme.space4

        Repeater {
            model: event.piece.signs.split(" ").filter(sign => sign.length > 0)

            Icon {
                required property string modelData

                objectName: "sign-" + modelData
                glyph: modelData
                size: Theme.iconSm
                color: event.lit ? Theme.accentOn : modelData === "error" ? Theme.negative : modelData === "warning" ? Theme.warning : Theme.muted
            }
        }
    }

    // What is left for the words.
    readonly property real wordsX: mark.x + mark.width + Theme.eventMarkGap
    readonly property real wordsEnd: width - Theme.eventMarkGap
                                     - (signs.visible && signs.width > 0 ? signs.width + Theme.space4 : 0)

    Label {
        id: lineTime

        objectName: "eventLineTime"
        visible: event.isLine
        x: event.wordsX
        anchors.verticalCenter: parent.verticalCenter
        textStyle: Label.Sm
        tone: event.lit ? Label.AccentOn : Label.Muted
        text: visible ? event.piece.timeText : ""
        font.features: { "tnum": 1 }
        Accessible.ignored: true
    }

    AnyScriptLabel {
        id: title

        readonly property real firstMiddle: event.tall && lineCount > 0 ? height / lineCount / 2 : height / 2
        readonly property real room: Math.max(0, event.wordsEnd - x)
        // Measured again with the font: its height changes with the size of the text.
        readonly property real longestWord: titleMetrics.height <= 0 ? 0 : event.piece.title.split(/\s+/)
            .reduce((most, word) => Math.max(most, titleMetrics.advanceWidth(word)), 0)

        objectName: "eventTitle"
        x: event.isLine && lineTime.text.length > 0 ? lineTime.x + lineTime.width + Theme.eventMarkGap : event.wordsX
        y: event.tall ? Theme.space4 : Math.round((event.height - height) / 2)
        width: room
        textStyle: Label.Sm
        weight: event.isLine ? Theme.weightRegular : Theme.weightMedium
        tone: event.lit ? Label.AccentOn : event.piece.over ? Label.Muted : Label.Normal
        text: event.piece.title
        font.strikeout: event.meaning === "cancelled"
        elide: Text.ElideRight
        // A word that is longer than a line is cut at its end, not run over the edge or broken anywhere.
        wrapMode: event.tall && longestWord <= room ? Text.WordWrap : Text.NoWrap
        // A second line as soon as the time keeps its own under it.
        maximumLineCount: event.tall && event.height >= Theme.space4 + 3 * styleLineHeight ? 2 : 1
        Accessible.ignored: true
    }

    AnyScriptLabel {
        objectName: "eventTime"
        readonly property string words: [event.tall ? event.piece.rangeText : event.piece.timeText, event.piece.placeText]
            .filter(part => part.length > 0).join(" · ")
        readonly property real besideX: title.x + title.contentWidth + Theme.space6

        x: event.tall ? Theme.space8 : besideX
        y: event.tall ? title.y + title.height : title.y
        width: Math.max(0, event.tall ? event.width - x - Theme.eventMarkGap : event.wordsEnd - x)
        // Beside the title it stands only when that is whole and at least the time has room.
        visible: !event.isLine && text.length > 0
                 && (event.tall ? y + height <= event.height : !title.truncated && width >= timeMetrics.advanceWidth)
        textStyle: Label.Sm
        tone: event.lit ? Label.AccentOn : event.piece.over ? Label.Muted : Label.Soft
        text: event.form === CalendarEvent.Bar ? "" : words
        elide: Text.ElideRight
        maximumLineCount: 1
        Accessible.ignored: true
    }

    FontMetrics {
        id: titleMetrics

        font: title.font
    }
    TextMetrics {
        id: timeMetrics

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        text: event.piece.timeText
    }

    FocusRing {
        objectName: "eventRing"
        shown: event.piece.current || event.host !== null && event.piece.held === "new"
        inside: true
        onAccent: event.lit
        targetRadius: Theme.eventRadius
    }

    MouseArea {
        id: press

        // Its end is taken by the lower edge, or the right one of a bar.
        readonly property bool onEnd: isEnd(mouseX, mouseY)
        property point start
        property bool atEnd: false
        // It is being dragged: letting go is no click then.
        property bool pulling: false
        property bool wasPulled: false

        function isEnd(x: real, y: real): bool {
            return event.movable && !event.isLine && !event.cutAtEnd
                && (event.across ? x > width - Theme.eventEdge && width > 3 * Theme.eventEdge
                                 : y > height - Theme.eventEdge && height > 2 * Theme.eventEdge)
        }
        function scenePoint(mouse: var): point {
            return mapToItem(null, mouse.x, mouse.y)
        }

        anchors.fill: parent
        hoverEnabled: true
        preventStealing: true
        acceptedButtons: event.host ? Qt.LeftButton | Qt.RightButton : Qt.LeftButton
        cursorShape: !pulling && !onEnd || pulling && !atEnd ? Qt.ArrowCursor : event.across ? Qt.SizeHorCursor : Qt.SizeVerCursor
        onPressed: (mouse) => {
            start = Qt.point(mouse.x, mouse.y)
            // The pointer may come down without having moved here first.
            atEnd = isEnd(mouse.x, mouse.y)
            wasPulled = false
            if (mouse.button === Qt.RightButton)
                event.host.menuAt(event.piece.index, event, start)
        }
        onPositionChanged: (mouse) => {
            if (!(pressedButtons & Qt.LeftButton) || !event.movable)
                return
            if (!pulling && !wasPulled && Math.max(Math.abs(mouse.x - start.x), Math.abs(mouse.y - start.y))
                                          >= Application.styleHints.startDragDistance) {
                pulling = wasPulled = true
                event.host.grab(event.piece.index, atEnd, mapToItem(null, start.x, start.y))
            }
            if (pulling)
                event.host.pullTo(scenePoint(mouse), (mouse.modifiers & Qt.ShiftModifier) !== 0)
        }
        onReleased: {
            if (pulling)
                event.host.letGo()
            pulling = false
        }
        onCanceled: {
            if (pulling)
                event.host.calendar.putBack()
            pulling = false
        }
        onClicked: (mouse) => {
            if (mouse.button === Qt.LeftButton && !wasPulled)
                event.pressed()
        }
        onDoubleClicked: (mouse) => {
            if (mouse.button === Qt.LeftButton)
                event.doubleClicked()
        }
    }

    // Its title typed in place (F2): over the event, and wider than a narrow one.
    Loader {
        z: 1
        active: event.naming
        width: Math.max(event.width, Theme.scaled(Theme.eventTitleWidth))
        // Not over the right edge of the view.
        x: event.naming ? Math.min(0, event.host.width - event.mapToItem(event.host, 0, 0).x - width) : 0
        sourceComponent: ActionsRename {
            fieldName: "Title"
            fieldHeight: Theme.controlSm
            nameStart: Theme.space6
            grounded: true
            initialText: event.host.calendar.editText
            problem: event.host.calendar.editProblem
            onAccepted: (text) => event.host.named(text)
            onCancelled: event.host.namingCancelled()
            Component.onCompleted: start()
        }
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: piece.spokenName
    Accessible.selectable: true
    Accessible.selected: piece.current
    Accessible.focusable: true
    Accessible.focused: piece.current && listFocused
    Accessible.onPressAction: event.pressed()
}
