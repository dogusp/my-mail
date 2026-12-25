pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One row of the agenda (DESIGN §3.15). `kind` says which:
// - `day`: the heading of a day ("Today"); `part`: that of a part of the results ("Coming up");
// - `all-day`: something that lasts all day, a filled line beside "All day"; `more` ("2 more") shows
//   the rest of them;
// - `event`: a meeting: its times, title, place, what it overlaps with, and "Join" when it is time;
// - `now`: the line at the present time;
// - `nothing`: a day without a meeting, and when the next one is.
Item {
    id: row

    required property int index
    required property string kind
    required property string title
    required property string start
    required property string end
    required property string place
    required property bool online
    required property string overlap
    required property bool past
    required property bool joinable
    required property bool current
    required property bool groupEnd
    required property string spokenName
    required property var model

    // How its calendar looks (§3.27): empty until calendars have a look, and then no sign is drawn.
    readonly property string shape: model.shape ?? ""
    readonly property string colour: model.colour ?? ""
    readonly property bool signed: shape.length > 0
    // What a search found in the title and the place, as `MatchText` takes it.
    readonly property string marks: model.marks ?? ""
    readonly property string placeMarks: model.placeMarks ?? ""

    // The width of the times, the same in every row.
    property real timeWidth: Theme.agendaTimeWidth
    property bool windowActive: true
    property bool focusShown: false
    property bool listFocused: false

    signal pressed()
    signal joinRequested()

    readonly property bool allDay: kind === "all-day" || kind === "more"
    readonly property bool choosable: allDay || kind === "event"
    // Everything on `accentFill` is `accentOn` (DESIGN §2.1, "Two selections").
    readonly property bool lit: current && windowActive
    readonly property color ink: lit ? Theme.accentOn : Theme.text
    readonly property color secondary: lit ? Theme.accentOn : current ? Theme.textSoft : Theme.muted

    implicitHeight: loader.implicitHeight

    Loader {
        id: loader

        anchors.left: parent.left
        anchors.right: parent.right
        sourceComponent: row.kind === "day" || row.kind === "part" ? dayPart
                       : row.allDay ? allDayPart
                       : row.kind === "event" ? eventPart
                       : row.kind === "now" ? nowPart
                       : row.kind === "nothing" ? nothingPart : null
    }

    Component {
        id: dayPart

        Item {
            implicitHeight: Theme.groupHeaderHeight + (row.index > 0 ? Theme.groupHeaderGap : 0)

            Label {
                objectName: "agendaDay"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Theme.space18
                anchors.rightMargin: Theme.space18
                anchors.bottom: parent.bottom
                height: Theme.groupHeaderHeight
                horizontalAlignment: Text.AlignLeft
                textStyle: row.kind === "part" ? Label.Base : Label.Sm
                weight: row.kind === "part" ? Theme.weightSemiBold : Theme.weightMedium
                tone: row.kind === "part" ? Label.Normal : Label.Muted
                text: row.title
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }
    }

    Component {
        id: allDayPart

        Item {
            // The first of the day has the words beside it and a little more above.
            implicitHeight: bar.y + bar.height + Theme.space4 + (row.groupEnd ? Theme.space4 : 0)

            Label {
                objectName: "agendaAllDay"
                x: Theme.space18
                y: bar.y
                width: row.timeWidth
                height: bar.height
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: Label.Muted
                text: row.start
                Accessible.ignored: true
            }

            Rectangle {
                id: bar

                objectName: "agendaBar"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Theme.space18 + row.timeWidth + Theme.agendaRowGap
                anchors.rightMargin: Theme.space18
                y: row.start.length > 0 ? Theme.space4 : 0
                height: Theme.controlSm
                radius: Theme.radiusControl
                color: row.lit ? Theme.accentFill
                     : row.signed ? Theme.mix(Theme.pane, Theme.calendarColour(row.colour), Theme.eventTint)
                                  : Theme.selectionInactive
                border.width: row.current || Theme.contrast ? Theme.borderWidth : 0
                border.color: Theme.accent

                Rectangle {
                    anchors.fill: parent
                    radius: parent.radius
                    color: hover.hovered && !row.current ? Theme.hover : Theme.none
                }

                Rectangle {
                    objectName: "agendaBarEdge"
                    visible: row.signed && !row.lit
                    width: Theme.eventBar
                    height: parent.height
                    topLeftRadius: parent.radius
                    bottomLeftRadius: parent.radius
                    color: Theme.calendarColour(row.colour)
                }
                Sign {
                    id: barSign

                    anchors.left: parent.left
                    anchors.leftMargin: Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                }

                AnyScriptLabel {
                    id: barTitle

                    objectName: "agendaTitle"
                    visible: row.marks.length === 0
                    anchors.left: row.signed ? barSign.right : parent.left
                    anchors.right: parent.right
                    anchors.leftMargin: row.signed ? Theme.eventMarkGap : Theme.space10
                    anchors.rightMargin: Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Md
                    color: row.ink
                    text: row.title
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    Accessible.ignored: true
                }

                MatchText {
                    objectName: "agendaFound"
                    anchors.fill: barTitle
                    visible: !barTitle.visible
                    text: visible ? row.title : ""
                    marks: row.marks
                    color: row.ink
                    pixelSize: Theme.textMd
                    underlined: row.lit
                }

                FocusRing {
                    shown: row.focusShown
                    inside: true
                    onAccent: row.lit
                }
                HoverHandler {
                    id: hover
                }
                TapHandler {
                    onTapped: row.pressed()
                }
            }
        }
    }

    Component {
        id: eventPart

        Item {
            implicitHeight: Math.max(times.height, words.height) + 2 * Theme.agendaRowPadding

            Item {
                id: body

                anchors.fill: parent
                anchors.leftMargin: Theme.space6
                anchors.rightMargin: Theme.space6

                SelectionFill {
                    objectName: "agendaSelection"
                    anchors.fill: parent
                    visible: row.current
                    content: true
                    windowActive: row.windowActive
                }
                Rectangle {
                    objectName: "agendaOverlay"
                    anchors.fill: parent
                    radius: Theme.radiusControl
                    color: hover.hovered && !row.current ? Theme.hover : Theme.none
                }

                Column {
                    id: times

                    x: Theme.space12
                    y: Theme.agendaRowPadding
                    width: row.timeWidth

                    Label {
                        objectName: "agendaStart"
                        textStyle: Label.Md
                        lineHeight: Theme.textBaseLine
                        weight: Theme.weightMedium
                        font.features: { "tnum": 1 }
                        color: row.lit ? Theme.accentOn : row.past && !row.current ? Theme.muted : Theme.text
                        text: row.start
                        Accessible.ignored: true
                    }
                    Label {
                        objectName: "agendaEnd"
                        textStyle: Label.Sm
                        font.features: { "tnum": 1 }
                        color: row.secondary
                        text: row.end
                        Accessible.ignored: true
                    }
                }

                Column {
                    id: words

                    anchors.left: times.right
                    anchors.leftMargin: Theme.agendaRowGap
                    anchors.right: join.visible ? join.left : parent.right
                    anchors.rightMargin: Theme.agendaRowGap
                    anchors.verticalCenter: parent.verticalCenter

                    Item {
                        width: parent.width
                        implicitHeight: eventTitle.implicitHeight

                        Sign {
                            id: titleSign

                            anchors.verticalCenter: parent.verticalCenter
                        }
                        AnyScriptLabel {
                            id: eventTitle

                            objectName: "agendaTitle"
                            visible: row.marks.length === 0
                            x: row.signed ? titleSign.width + Theme.space8 : 0
                            width: parent.width - x
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            weight: row.past ? Theme.weightRegular : Theme.weightMedium
                            color: row.lit ? Theme.accentOn : row.past && !row.current ? Theme.muted : Theme.text
                            text: row.title
                            elide: Text.ElideRight
                            maximumLineCount: 1
                            Accessible.ignored: true
                        }
                        MatchText {
                            objectName: "agendaFound"
                            anchors.fill: eventTitle
                            visible: !eventTitle.visible
                            text: visible ? row.title : ""
                            marks: row.marks
                            color: eventTitle.color
                            underlined: row.lit
                        }
                    }
                    Mark {
                        objectName: "agendaPlace"
                        width: parent.width
                        glyph: row.online ? "video" : "place"
                        glyphColor: row.secondary
                        color: row.secondary
                        text: row.place
                        marks: row.placeMarks
                    }
                    Mark {
                        objectName: "agendaOverlap"
                        width: parent.width
                        glyph: "warning"
                        glyphColor: row.lit ? Theme.accentOn : Theme.warning
                        color: row.lit ? Theme.accentOn : Theme.textSoft
                        text: row.overlap
                    }
                }

                FocusRing {
                    shown: row.focusShown
                    inside: true
                    onAccent: row.lit
                }
                HoverHandler {
                    id: hover
                }
                TapHandler {
                    onTapped: row.pressed()
                }

                // Not a Tab stop: the list is one, and the details have the same button.
                Button {
                    id: join

                    objectName: "agendaJoin"
                    visible: row.joinable
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space12
                    anchors.verticalCenter: parent.verticalCenter
                    variant: Button.Primary
                    size: Button.Compact
                    onSelection: row.lit
                    focusPolicy: Qt.NoFocus
                    text: "Join"
                    Accessible.description: row.title
                    onClicked: row.joinRequested()
                }
            }
        }
    }

    Component {
        id: nowPart

        Item {
            implicitHeight: Theme.textSmLine + 2 * Theme.nowLinePadding

            Text {
                id: time

                objectName: "agendaNow"
                x: Theme.space18
                width: row.timeWidth
                height: parent.height
                verticalAlignment: Text.AlignVCenter
                text: row.start
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: Theme.weightSemiBold
                font.features: { "tnum": 1 }
                color: Theme.accent
                Accessible.ignored: true
            }
            Rectangle {
                objectName: "agendaNowLine"
                anchors.left: time.right
                anchors.leftMargin: Theme.space8
                anchors.right: parent.right
                anchors.rightMargin: Theme.space18
                anchors.verticalCenter: parent.verticalCenter
                height: Theme.nowLineHeight
                radius: height / 2
                color: Theme.accent
            }
        }
    }

    Component {
        id: nothingPart

        Item {
            implicitHeight: Theme.emptyDayTop + lines.height + Theme.emptyDayBottom

            Column {
                id: lines

                y: Theme.emptyDayTop
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.leftMargin: Theme.space24
                anchors.rightMargin: Theme.space24
                spacing: Theme.space4

                Icon {
                    anchors.horizontalCenter: parent.horizontalCenter
                    glyph: "empty-agenda"
                    size: Theme.iconEmpty
                }
                Label {
                    objectName: "agendaNothing"
                    width: parent.width
                    topPadding: Theme.space8
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textStyle: Label.Lg
                    weight: Theme.weightMedium
                    text: row.title
                    Accessible.ignored: true
                }
                Label {
                    objectName: "agendaNothingNote"
                    visible: text.length > 0
                    width: parent.width
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: row.place
                    Accessible.ignored: true
                }
            }
        }
    }

    // The sign of its calendar; on the accent it is white, as everything there.
    component Sign: CalendarMark {
        objectName: "agendaSign"
        visible: row.signed
        shape: row.shape
        colour: row.colour
        color: row.lit ? Theme.accentOn : Theme.mix(Theme.calendarColour(row.colour), Theme.text, Theme.eventMarkMix)
    }

    // A small mark and the words after it: a place, an overlap.
    component Mark: Item {
        id: mark

        property string glyph
        property color glyphColor
        property color color
        property string text
        property string marks

        visible: text.length > 0
        implicitHeight: Theme.textSmLine

        Icon {
            id: picture

            anchors.verticalCenter: parent.verticalCenter
            glyph: mark.glyph
            size: Theme.iconInline
            color: mark.glyphColor
        }
        Text {
            id: markWords

            objectName: "markWords"
            visible: mark.marks.length === 0
            anchors.left: picture.right
            anchors.leftMargin: Theme.agendaMarkGap
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            text: mark.text
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textSm
            color: mark.color
            elide: Text.ElideRight
            maximumLineCount: 1
        }
        MatchText {
            anchors.fill: markWords
            visible: !markWords.visible
            text: visible ? mark.text : ""
            marks: mark.marks
            pixelSize: Theme.textSm
            color: mark.color
            underlined: row.lit
        }
    }

    Accessible.role: kind === "day" || kind === "part" ? Accessible.Heading
                   : kind === "now" ? Accessible.Separator
                   : choosable ? Accessible.ListItem : Accessible.StaticText
    Accessible.name: spokenName
    Accessible.selectable: choosable
    Accessible.selected: current
    Accessible.focusable: choosable
    Accessible.focused: focusShown || (listFocused && current)
    Accessible.onPressAction: if (choosable) pressed()
}
