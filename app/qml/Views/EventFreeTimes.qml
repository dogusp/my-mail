pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import QtQuick.Templates as T
import MyMail

// "When everybody can" (DESIGN §3.29): the suggested times, and a day with a column for each person, the event's own time as a frame
// over all of them. A press or a drag there, or the keys, choose another; free time is never coloured. The core (`times`) knows who
// is free and says each column in words.
FocusScope {
    id: panel

    required property var times
    // On its own page the bar over it says what it is.
    property bool titled: true
    readonly property alias timeGrid: grid

    readonly property int hourHeight: Theme.freeTimesHour
    readonly property real namesWidth: Math.ceil(metrics.advanceWidth) + Theme.space8

    function focusTimes(reason: int) {
        (list.count > 0 ? list : grid).forceActiveFocus(reason)
    }

    TextMetrics {
        id: metrics

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textXs
        font.features: { "tnum": 1 }
        text: panel.times.widestTime
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    Column {
        id: heading

        x: Theme.space14
        y: Theme.space10
        width: parent.width - 2 * x
        spacing: Theme.space8

        Label {
            visible: panel.titled
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: "When everybody can"
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
        }

        T.Control {
            id: list

            readonly property int count: panel.times.suggestions.length
            property int cursor: Math.max(0, panel.times.suggestions.findIndex(one => one.chosen))

            objectName: "freeSuggestions"
            visible: count > 0
            width: parent.width
            implicitHeight: implicitContentHeight
            padding: 0
            focusPolicy: Qt.StrongFocus

            contentItem: Column {
                spacing: Theme.space2

                Repeater {
                    model: panel.times.suggestions

                    Rectangle {
                        id: row

                        required property int index
                        required property var modelData

                        objectName: "suggestion" + index
                        width: list.availableWidth
                        implicitHeight: Math.max(Theme.menuRowTall, words.height + Theme.space8)
                        radius: Theme.radiusControl
                        color: modelData.chosen ? Theme.selection : press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none
                        border.width: !modelData.chosen ? 0 : Theme.contrast ? Theme.contrastFrame : Theme.borderWidth
                        border.color: Theme.accent

                        Column {
                            id: words

                            x: Theme.space10
                            width: parent.width - 2 * x
                            anchors.verticalCenter: parent.verticalCenter

                            Label {
                                width: parent.width
                                weight: Theme.weightMedium
                                text: row.modelData.title
                                elide: Text.ElideRight
                                Accessible.ignored: true
                            }
                            AnyScriptLabel {
                                width: parent.width
                                horizontalAlignment: Text.AlignLeft
                                textStyle: Label.Sm
                                tone: row.modelData.chosen ? Label.Soft : Label.Muted
                                text: row.modelData.note
                                elide: Text.ElideRight
                                Accessible.ignored: true
                            }
                        }
                        FocusRing {
                            shown: row.index === list.cursor && list.visualFocus
                        }
                        HoverHandler {
                            id: hover
                        }
                        TapHandler {
                            id: press

                            onTapped: {
                                list.forceActiveFocus(Qt.MouseFocusReason)
                                list.focusReason = Qt.MouseFocusReason
                                panel.times.chooseSuggestion(row.index)
                            }
                        }

                        Accessible.role: Accessible.RadioButton
                        Accessible.name: modelData.title + ". " + modelData.note
                        Accessible.checkable: true
                        Accessible.checked: modelData.chosen
                        Accessible.focusable: true
                        Accessible.focused: index === list.cursor && list.activeFocus
                        Accessible.onPressAction: panel.times.chooseSuggestion(index)
                    }
                }
            }

            Keys.onPressed: (event) => {
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                if (event.key === Qt.Key_Down || event.key === Qt.Key_Up) {
                    const chosen = panel.times.suggestions.some(one => one.chosen)
                    const next = chosen ? cursor + (event.key === Qt.Key_Down ? 1 : -1) : 0
                    if (next >= 0 && next < count)
                        panel.times.chooseSuggestion(next)
                } else if ([Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter].includes(event.key)) {
                    panel.times.chooseSuggestion(cursor)
                } else {
                    return
                }
                focusReason = Qt.TabFocusReason
                event.accepted = true
            }

            Accessible.role: Accessible.Grouping
            Accessible.name: "Suggested times"
        }

        Label {
            objectName: "freeNote"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: panel.times.note
            wrapMode: Text.Wrap
        }

        Item {
            width: parent.width
            height: Theme.control

            Rectangle {
                y: -Theme.space4
                visible: list.visible
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
            Label {
                objectName: "freeDay"
                anchors.verticalCenter: parent.verticalCenter
                width: parent.width - before.width - after.width - Theme.space8
                weight: Theme.weightSemiBold
                text: panel.times.dayText
                elide: Text.ElideRight
            }
            IconButton {
                id: before

                objectName: "freeBefore"
                anchors.right: after.left
                iconName: "chevron-left"
                text: "Previous day"
                onClicked: panel.times.goDay(-1)
            }
            IconButton {
                id: after

                objectName: "freeAfter"
                anchors.right: parent.right
                iconName: "chevron-right"
                text: "Next day"
                onClicked: panel.times.goDay(1)
            }
        }

        // Whose column is whose: each says it under the pointer, and to the keyboard with Left and Right.
        T.Control {
            id: faces

            readonly property int count: panel.times.columns.length
            property int cursor: 0

            function go(face: int) {
                cursor = Math.max(0, Math.min(count - 1, face))
                Accessible.announce(panel.times.columns[cursor].name)
            }

            objectName: "freeFaces"
            visible: count > 1
            width: parent.width
            height: Theme.avatarCard
            padding: 0
            focusPolicy: Qt.TabFocus
            onCountChanged: cursor = Math.max(0, Math.min(count - 1, cursor))

            Keys.onPressed: (event) => {
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                if (event.key === Qt.Key_Left)
                    go(cursor - 1)
                else if (event.key === Qt.Key_Right)
                    go(cursor + 1)
                else if (event.key === Qt.Key_Home)
                    go(0)
                else if (event.key === Qt.Key_End)
                    go(count - 1)
                else
                    return
                event.accepted = true
            }

            Accessible.role: Accessible.List
            Accessible.name: "Whose column is whose"
            Accessible.description: panel.times.columns[cursor]?.name ?? ""
            Accessible.focusable: true

            Repeater {
                model: panel.times.columns

                Avatar {
                    id: face

                    required property int index
                    required property var modelData

                    objectName: "freeFace" + index
                    x: panel.namesWidth + Math.round((index + 0.5) * grid.columnWidth - width / 2)
                    size: Theme.avatarCard
                    textSize: Theme.textXs
                    initials: modelData.initials

                    FocusRing {
                        shown: faces.visualFocus && face.index === faces.cursor
                        targetRadius: face.width / 2
                    }
                    HoverHandler {
                        id: faceHover
                    }
                    ToolTip {
                        objectName: "freeFaceName"
                        visible: faceHover.hovered || faces.visualFocus && face.index === faces.cursor
                        text: face.modelData.name
                    }
                }
            }
        }
    }

    Flickable {
        id: scroll

        // The chosen time is in the middle, or the first hour of work.
        function showTime() {
            const at = panel.times.from >= 0 ? (panel.times.from + panel.times.until) / 2 * panel.hourHeight / 60 - height / 2
                                             : panel.times.workFrom * panel.hourHeight / 60
            contentY = Math.max(0, Math.min(contentHeight - height, at))
        }
        // As far as it takes to see it while the keys move it.
        function keepInSight() {
            const from = panel.times.from * panel.hourHeight / 60
            const until = panel.times.until * panel.hourHeight / 60
            if (from < contentY)
                contentY = Math.max(0, from - Theme.space12)
            else if (until > contentY + height)
                contentY = Math.min(contentHeight - height, until + Theme.space12 - height)
        }

        objectName: "freeScroll"
        x: Theme.space14
        anchors.top: heading.bottom
        anchors.topMargin: Theme.space8
        anchors.bottom: parent.bottom
        width: parent.width - 2 * x
        contentWidth: width
        contentHeight: 24 * panel.hourHeight
        boundsBehavior: Flickable.StopAtBounds
        clip: true
        onHeightChanged: if (!grid.activeFocus) Qt.callLater(showTime)

        T.ScrollBar.vertical: ScrollBar {}

        Connections {
            target: panel.times

            function onSuggestionsChanged() {
                Qt.callLater(scroll.showTime)
            }
        }

        Repeater {
            model: panel.times.hours

            Item {
                id: hour

                required property int index
                required property string modelData

                y: index * panel.hourHeight
                width: scroll.width

                Label {
                    visible: hour.index > 0
                    y: -Math.round(height / 2)
                    textStyle: Label.Xs
                    weight: Theme.weightRegular
                    tone: Label.Muted
                    font.features: { "tnum": 1 }
                    text: hour.modelData
                    Accessible.ignored: true
                }
                Rectangle {
                    x: panel.namesWidth
                    width: parent.width - x
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }
        }

        T.Control {
            id: grid

            readonly property int people: Math.max(1, panel.times.columns.length)
            readonly property real columnWidth: width / people

            function minuteAt(y: real): real {
                return Math.max(0, Math.min(24 * 60, y * 60 / panel.hourHeight))
            }

            objectName: "freeGrid"
            x: panel.namesWidth
            width: scroll.width - x
            height: scroll.contentHeight
            focusPolicy: Qt.StrongFocus

            Repeater {
                model: panel.times.columns

                Rectangle {
                    id: person

                    required property int index
                    required property var modelData

                    objectName: "freeColumn" + index
                    x: Math.round(index * grid.columnWidth)
                    width: Math.round((index + 1) * grid.columnWidth) - x
                    height: grid.height
                    color: modelData.known ? Theme.none : Theme.window

                    Rectangle {
                        width: Theme.borderWidth
                        height: parent.height
                        color: Theme.border
                    }
                    Label {
                        objectName: "freeUnknown"
                        visible: !person.modelData.known
                        width: parent.width
                        y: Math.max(0, scroll.contentY) + Theme.space8
                        horizontalAlignment: Text.AlignHCenter
                        tone: Label.Muted
                        text: "?"
                        Accessible.ignored: true
                    }
                    Repeater {
                        model: person.modelData.blocks

                        Rectangle {
                            id: block

                            required property var modelData
                            readonly property string kind: modelData.kind

                            objectName: "freeBlock-" + kind
                            x: Theme.space4
                            y: modelData.from * panel.hourHeight / 60 + Theme.borderWidth
                            width: person.width - 2 * x
                            height: Math.max(Theme.space4, (modelData.until - modelData.from) * panel.hourHeight / 60 - Theme.space2)
                            radius: Theme.eventRadius
                            color: kind === "busy" ? Theme.freeBusy : kind === "away" ? Theme.freeSecond : Theme.none
                            border.width: kind === "away" ? Theme.borderWidth : 0
                            border.color: Theme.freeBusy

                            Loader {
                                anchors.fill: parent
                                active: block.kind === "maybe"
                                sourceComponent: Shape {
                                    objectName: "freeStripes"

                                    ShapePath {
                                        strokeWidth: -1
                                        fillGradient: LinearGradient {
                                            readonly property real reach: 2 * Theme.eventStripe * Math.SQRT1_2

                                            spread: ShapeGradient.RepeatSpread
                                            x1: 0
                                            y1: 0
                                            x2: reach
                                            y2: reach

                                            GradientStop { position: 0; color: Theme.freeBusy }
                                            GradientStop { position: 0.5; color: Theme.freeBusy }
                                            GradientStop { position: 0.5; color: Theme.freeSecond }
                                            GradientStop { position: 1; color: Theme.freeSecond }
                                        }

                                        PathRectangle {
                                            width: block.width
                                            height: block.height
                                            radius: Theme.eventRadius
                                        }
                                    }
                                }
                            }
                            Icon {
                                visible: block.kind === "away" && block.height >= height
                                anchors.centerIn: parent
                                size: Theme.iconRow
                                glyph: "away"
                            }
                        }
                    }

                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.spoken
                }
            }

            // The event's own time.
            Rectangle {
                objectName: "freeFrame"
                visible: panel.times.from >= 0
                y: panel.times.from * panel.hourHeight / 60
                width: parent.width
                height: Math.max(Theme.space8, (panel.times.until - panel.times.from) * panel.hourHeight / 60)
                radius: Theme.eventRadius
                color: Theme.none
                border.width: Theme.focusRingWidth
                border.color: Theme.accent

                Rectangle {
                    anchors.centerIn: parent
                    width: time.implicitWidth + 2 * Theme.space8
                    height: time.implicitHeight + Theme.space2
                    radius: Theme.eventRadius
                    color: Theme.selection

                    Label {
                        id: time

                        anchors.centerIn: parent
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        font.features: { "tnum": 1 }
                        text: panel.times.timeText
                        Accessible.ignored: true
                    }
                }
                FocusRing {
                    shown: grid.visualFocus
                    targetRadius: Theme.eventRadius
                }
            }

            MouseArea {
                anchors.fill: parent
                // A drag here chooses; the wheel still scrolls.
                preventStealing: true
                onPressed: (mouse) => {
                    grid.forceActiveFocus(Qt.MouseFocusReason)
                    grid.focusReason = Qt.MouseFocusReason
                    panel.times.press(grid.minuteAt(mouse.y))
                }
                onPositionChanged: (mouse) => panel.times.pull(grid.minuteAt(mouse.y))
                onReleased: panel.times.release()
                onCanceled: panel.times.release()
            }

            Keys.onPressed: (event) => {
                const plain = event.modifiers & ~Qt.KeypadModifier
                const step = event.key === Qt.Key_Down ? 1 : event.key === Qt.Key_Up ? -1 : 0
                if (step !== 0 && plain === Qt.NoModifier)
                    panel.times.nudge(step)
                else if (step !== 0 && plain === Qt.ShiftModifier)
                    panel.times.stretch(step)
                else if (plain === Qt.NoModifier && (event.key === Qt.Key_Left || event.key === Qt.Key_Right))
                    panel.times.goDay(event.key === Qt.Key_Left ? -1 : 1)
                else
                    return
                focusReason = Qt.TabFocusReason
                event.accepted = true
                Accessible.announce(panel.times.spoken)
                Qt.callLater(scroll.keepInSight)
            }

            Accessible.role: Accessible.Slider
            Accessible.name: "The event's time"
            Accessible.description: panel.times.spoken
            Accessible.focusable: true
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "When everybody can"
}
