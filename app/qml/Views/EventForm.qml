pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A new event, or one that is changed (DESIGN §3.29), with "When everybody can" beside it. The core (`form`) reads what is typed, says
// what is wrong and what the choices are; the people, the text and the files are those of the writing window. Where there is no room
// for the panel it is a line under When, and "Find a time…" opens it as a page over the form (§3.44).
FocusScope {
    id: view

    // The core's `EventDraft`, with `EventRepeat`, the day pickers (the first day, the last, and the last of a series) and the zones.
    required property var form
    required property var repeat
    required property var startDay
    required property var endDay
    required property var untilDay
    // `FreeTimes`; without it nothing of "When everybody can" is there.
    property var freeTimes: null
    required property var zones
    // `EventGuests` of the people and of the optional ones, and the words as a `Draft` has them.
    required property var people
    required property var optionalPeople
    required property var words
    // `EventSuggestions` and `EventDraftFiles`; without them nobody is suggested, and nothing can be attached.
    property var suggestions: null
    property var files: null

    readonly property bool hasTimes: freeTimes !== null
    readonly property bool attaches: files !== null && form.attaches

    readonly property bool wide: steps.firstShown && steps.secondShown
    readonly property bool roomy: body.width >= Theme.composeLabelsMinWidth
    readonly property bool fixed: form.held || form.ownPart
    readonly property real labelWidth: Theme.scaled(Theme.composeLabelWidth)
    readonly property real valueX: Theme.space16 + labelWidth + Theme.space8
    // Another time is being looked for on the page "When everybody can": it counts once it is used. The page stays what it is when the
    // window gets wide and has the times beside the form.
    property bool finding: false
    // Only the width opened the page, with this time chosen.
    property string foundWith
    readonly property var inputMethod: Qt.inputMethod

    function focusStart() {
        (form.startsAt === "people" ? peopleField.input : title).forceActiveFocus(Qt.OtherFocusReason)
    }

    // What is still in a field counts, and the core gets the text before it acts on it.
    function settle() {
        if (Window.active)
            inputMethod.commit()
        // The form goes as it is read there.
        dropFinding()
        for (const field of [peopleField, optionalField]) {
            if (field.input.text.length > 0)
                field.commit()
        }
        writing.flush()
    }
    function send() {
        settle()
        form.send()
    }
    // What is thrown away can be brought back: all of what was typed.
    function discard() {
        settle()
        form.discard()
    }
    function find() {
        startFinding("")
        steps.open(findButton, Qt.TabFocusReason)
    }
    function startFinding(chosen: string) {
        if (finding || !hasTimes)
            return
        freeTimes.begin()
        foundWith = chosen
        finding = true
    }
    function dropFinding() {
        if (!finding)
            return
        freeTimes.putBack()
        finding = false
    }
    function leaveFinding(use: bool) {
        if (!use)
            dropFinding()
        else if (finding)
            freeTimes.use()
        finding = false
        if (!steps.back(Qt.TabFocusReason))
            focusTimes(Qt.TabFocusReason)
    }
    function focusTimes(reason: int) {
        (times.item as EventFreeTimes)?.focusTimes(reason)
    }

    // The form, and the times beside it or in its place (§3.44).
    PaneSteps {
        id: steps

        narrow: !view.hasTimes || view.width < Theme.scaled(Theme.onePaneBelow)
        area: view
        secondPart: page
        onSecondEntered: (reason) => view.focusTimes(reason)
        onFirstEntered: (reason) => findButton.forceActiveFocus(reason)
        onOpenedChanged: {
            if (opened)
                view.startFinding(view.freeTimes.chosenText)
            else if (!narrow && view.finding && view.foundWith === view.freeTimes.chosenText)
                view.dropFinding()
        }
    }
    // What had the keyboard is not there in this width: the button of the times and the times themselves.
    onWideChanged: Qt.callLater(view.keepFocus)
    function keepFocus() {
        const item = Window.activeFocusItem
        if (!activeFocus || (item.visible && item !== view && item !== page))
            return
        if (steps.secondShown)
            focusTimes(Qt.OtherFocusReason)
        else
            title.forceActiveFocus(Qt.OtherFocusReason)
    }

    // What has to be put right gets the keyboard.
    Connections {
        target: view.form

        function onProblemRaised() {
            if (view.form.problemField === "files") {
                (tray.item as EventFiles)?.focusWrong()
                return
            }
            const field = { when: start.input, until: end.input, calendar: calendars, people: peopleField.input }[view.form.problemField]
            field?.forceActiveFocus(Qt.OtherFocusReason)
        }
        function onAnnouncement(text: string) {
            view.Accessible.announce(text)
        }
        // What was typed while it waited goes along.
        function onFilesAttached(sends: bool) {
            view.settle()
            if (sends)
                view.form.send()
            else
                view.form.close()
        }
        function onHeldChanged() {
            if (view.form.held)
                view.settle()
        }
    }

    // The notice over the form goes once it is answered.
    KeyboardKeeper { place: rows }

    component Line: Rectangle {
        width: parent?.width ?? 0
        height: Theme.borderWidth
        color: Theme.border
    }
    // A row of the form: its name at the left, what it holds beside it, under each other where there is no room.
    component Row: Item {
        id: row

        required property string label
        default property alias parts: flow.data
        property alias trailing: far.data
        property real spacing: Theme.space8
        readonly property real room: far.childrenRect.width > 0 ? far.width + Theme.space12 : 0

        width: parent?.width ?? 0
        implicitHeight: Math.max(Theme.controlXl, flow.height + 2 * Theme.space6)

        Label {
            x: Theme.space16
            width: view.labelWidth
            height: Theme.controlXl
            verticalAlignment: Text.AlignVCenter
            textStyle: Label.Md
            tone: Label.Muted
            text: row.label
            elide: Text.ElideRight
            Accessible.ignored: true
        }
        Flow {
            id: flow

            x: view.valueX
            y: Theme.space6
            width: Math.max(0, parent.width - x - Theme.space16 - row.room)
            spacing: row.spacing
        }
        Item {
            id: far

            anchors.right: parent.right
            anchors.rightMargin: Theme.space16
            y: Theme.space6
            width: childrenRect.width
            height: Theme.control
        }
        Line {
            anchors.bottom: parent.bottom
        }
    }
    EventActionBar {
        id: actionBar

        objectName: "formBar"
        visible: steps.firstShown
        width: parent.width
        height: implicitHeight
        form: view.form
        attaches: view.attaches
        onSendRequested: view.send()
        onDiscardRequested: view.discard()

        Line {
            anchors.bottom: parent.bottom
        }
    }

    // --- The rows, and the text under them ---
    Flickable {
        id: body

        objectName: "formBody"
        visible: steps.firstShown
        anchors.top: actionBar.bottom
        anchors.bottom: tray.top
        width: parent.width - (view.wide ? page.width : 0)
        contentWidth: width
        // The text takes what is left and never less than some lines of it; then the form scrolls as a whole.
        contentHeight: rows.height + formatBar.height + writing.height
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        clip: interactive

        T.ScrollBar.vertical: ScrollBar {}

        // What has the keyboard is on screen.
        readonly property Item used: Window.activeFocusItem
        onUsedChanged: Qt.callLater(body.showUsed)
        function showUsed() {
            if (!used || !rows.contains(rows.mapFromItem(used, 0, 0)))
                return
            let item = used
            while (item && item !== rows && item.parent !== body.contentItem)
                item = item.parent
            if (item !== rows)
                return
            const top = used.mapToItem(body.contentItem, 0, 0).y
            if (top - Theme.space12 < contentY)
                contentY = Math.max(0, top - Theme.space12)
            else if (top + used.height + Theme.space12 > contentY + height)
                contentY = top + used.height + Theme.space12 - height
        }

        Column {
            id: rows

            width: body.width

            Item {
                visible: notice.words.length > 0
                width: parent.width
                implicitHeight: notice.height + 2 * Theme.space12

                CalendarNotice {
                    id: notice

                    x: Theme.space16
                    y: Theme.space12
                    width: parent.width - 2 * x
                    notice: view.form.notice
                    onChosen: (id) => {
                        view.settle()
                        view.form.act(id)
                    }
                }
            }

            Row {
                label: "Calendar"

                CalendarChoice {
                    id: calendars

                    objectName: "formCalendar"
                    inset: 0
                    width: Math.min(implicitWidth, parent.width)
                    source: view.form
                    // With one there is nothing to choose. Somebody else's meeting can go to another calendar where its server moves it as it is.
                    // It has the keyboard when it was just used, so it rests and stays where Tab finds it.
                    resting: view.form.held || view.form.calendarNote.length > 0 || view.form.calendars.length < 2
                    invalid: view.form.problemField === "calendar"
                    problem: view.form.calendarNote
                }
                Label {
                    objectName: "formCalendarNote"
                    visible: text.length > 0
                    height: Theme.control
                    verticalAlignment: Text.AlignVCenter
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: view.form.calendarNote
                }
            }
            Item {
                width: parent.width
                height: Theme.controlXl

                Label {
                    x: Theme.space16
                    width: view.labelWidth
                    height: parent.height
                    verticalAlignment: Text.AlignVCenter
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: "Title"
                    Accessible.ignored: true
                }
                T.TextField {
                    id: title

                    objectName: "formTitle"
                    x: view.valueX
                    width: parent.width - x - Theme.space16
                    height: parent.height
                    verticalAlignment: TextInput.AlignVCenter
                    selectByMouse: true
                    focus: true
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textLg
                    font.weight: Theme.weightSemiBold
                    color: Theme.text
                    selectionColor: Theme.textMarked
                    selectedTextColor: Theme.textMarkedOn
                    background: null
                    text: view.form.title
                    readOnly: view.fixed
                    onTextEdited: view.form.setTitle(text)

                    FieldMenu {
                        target: title
                        spelling: true
                    }

                    Accessible.role: Accessible.EditableText
                    Accessible.name: "Title"
                }
                Line {
                    anchors.bottom: parent.bottom
                }
            }
            RecipientField {
                id: peopleField

                objectName: "formPeople"
                width: parent.width
                labelWidth: view.labelWidth
                label: "People"
                fieldName: "people"
                recipients: view.people
                suggestions: view.suggestions
                readOnly: view.fixed || view.form.peopleFixed
                note: view.form.peopleNote
                problem: view.form.problemField === "people" ? view.form.problemText : ""
                trailing: ToolbarButton {
                    objectName: "formShowOptional"
                    visible: !view.form.optionalShown && !view.fixed && !view.form.peopleFixed
                    text: "Optional"
                    onClicked: {
                        view.form.showOptional()
                        optionalField.input.forceActiveFocus(Qt.TabFocusReason)
                    }
                }

                Line {
                    anchors.bottom: parent.bottom
                }
            }
            Label {
                objectName: "formPeopleNote"
                visible: text.length > 0
                // Under the names.
                x: Theme.space16 + view.labelWidth + Theme.space8
                width: parent.width - x - Theme.space12
                topPadding: Theme.space4
                bottomPadding: Theme.space8
                textStyle: Label.Sm
                tone: Label.Muted
                text: view.form.peopleNote
                wrapMode: Text.Wrap
            }
            RecipientField {
                id: optionalField

                objectName: "formOptional"
                visible: view.form.optionalShown
                width: parent.width
                labelWidth: view.labelWidth
                label: "Optional"
                fieldName: "optional"
                recipients: view.optionalPeople
                suggestions: view.suggestions
                readOnly: view.fixed || view.form.peopleFixed

                Line {
                    anchors.bottom: parent.bottom
                }
            }

            Row {
                label: "When"

                component Day: SelectButton {
                    id: day

                    required property string name
                    required property var dates

                    width: Math.min(Theme.scaled(Theme.eventDateWidth), parent.width)
                    small: true
                    glyph: "calendar"
                    spokenName: name + ": " + text
                    enabled: !view.fixed
                    open: dayPanel.visible && dayPanel.parent === this
                    onClicked: dayPanel.openFor(day, visualFocus)
                }

                Day {
                    id: dayButton

                    objectName: "formDay"
                    name: "Day"
                    dates: view.startDay
                    text: view.form.dateText
                }
                EventTime {
                    id: start

                    objectName: "formFrom"
                    visible: !view.form.allDay
                    enabled: !view.fixed
                    name: "Start"
                    value: view.form.fromText
                    times: view.form.times
                    invalid: view.form.problemField === "when"
                    problem: invalid ? view.form.problemText : ""
                    onTyped: (text) => view.form.setFrom(text)
                }
                Label {
                    height: Theme.control
                    verticalAlignment: Text.AlignVCenter
                    tone: Label.Muted
                    text: "–"
                    visible: !view.form.allDay || untilDay.visible
                    Accessible.ignored: true
                }
                Day {
                    id: untilDay

                    objectName: "formUntilDay"
                    visible: view.form.untilDateText.length > 0
                    name: "Last day"
                    dates: view.endDay
                    text: view.form.untilDateText
                }
                EventTime {
                    id: end

                    objectName: "formUntil"
                    visible: !view.form.allDay
                    enabled: !view.fixed
                    name: "End"
                    value: view.form.untilText
                    times: view.form.untilTimes
                    notes: view.form.untilNotes
                    invalid: ["when", "until"].includes(view.form.problemField)
                    problem: invalid ? view.form.problemText : ""
                    onTyped: (text) => view.form.setUntil(text)
                }
                Label {
                    objectName: "formLength"
                    height: Theme.control
                    verticalAlignment: Text.AlignVCenter
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: view.form.lengthText
                }

                // The second line.
                Flow {
                    width: parent.width
                    spacing: Theme.space8

                    // Its box is in line with what stands over it, its larger target reaches out.
                    Item {
                        width: allDay.width - Theme.space8
                        height: allDay.height

                        CheckBox {
                            id: allDay

                            x: -Theme.space8
                            objectName: "formAllDay"
                            showText: true
                            text: "All day"
                            enabled: !view.fixed
                            value: view.form.allDay ? CheckMark.On : CheckMark.Off
                            onToggleRequested: view.form.setAllDay(!view.form.allDay)
                        }
                    }
                    EventChoice {
                        objectName: "formRepeat"
                        width: Math.min(implicitWidth, parent.width)
                        flat: true
                        menuWidth: Theme.scaled(Theme.repeatMenuWidth)
                        name: "Repeat"
                        text: view.form.repeatText
                        enabled: !view.fixed && view.form.repeats.length > 0
                        choices: view.form.repeats
                        onPicked: (index) => {
                            const id = view.form.repeats[index].id
                            view.form.chooseRepeat(id)
                            if (id === "else")
                                repeatPanel.show(this, visualFocus)
                        }
                    }
                    SelectButton {
                        id: zone

                        objectName: "formZone"
                        width: Math.min(implicitWidth, parent.width)
                        visible: !view.form.allDay
                        flat: true
                        small: true
                        text: view.form.zoneText
                        spokenName: "Time zone: " + text
                        enabled: !view.fixed
                        onClicked: zonePanel.show(zone, visualFocus)
                    }
                }

                // It says so and lets one go on.
                Column {
                    visible: view.form.warnings.length > 0
                    width: parent.width
                    spacing: Theme.space4

                    Repeater {
                        model: view.form.warnings

                        Item {
                            id: warning

                            required property int index
                            required property var modelData

                            objectName: "formWarning" + index
                            width: parent?.width ?? 0
                            implicitHeight: warningWords.height

                            Icon {
                                id: warningIcon

                                y: Math.round((Theme.textMdLine - height) / 2)
                                glyph: warning.modelData.icon
                                size: Theme.iconRow
                                color: warning.modelData.tone === "negative" ? Theme.negative
                                     : warning.modelData.tone === "warning" ? Theme.warning
                                     : warning.modelData.tone === "positive" ? Theme.positive : Theme.muted
                            }
                            AnyScriptLabel {
                                id: warningWords

                                x: warningIcon.width + Theme.space8
                                width: parent.width - x
                                horizontalAlignment: Text.AlignLeft
                                textStyle: Label.Md
                                tone: warning.modelData.tone === "negative" ? Label.Negative
                                    : warning.modelData.tone === "positive" ? Label.Positive
                                    : warning.modelData.tone === "muted" ? Label.Muted : Label.Soft
                                text: warning.modelData.text
                                wrapMode: Text.Wrap
                            }
                        }
                    }
                }

                // In place of the panel.
                Flow {
                    objectName: "formFree"
                    visible: view.hasTimes && !view.wide
                    width: parent.width
                    spacing: Theme.space8

                    Icon {
                        visible: freeLine.visible && (view.freeTimes?.shortGood ?? false)
                        height: Theme.controlSm
                        glyph: "check"
                        color: Theme.positive
                    }
                    Label {
                        id: freeLine

                        objectName: "formFreeText"
                        visible: text.length > 0
                        width: Math.min(freeMetrics.advanceWidth + Theme.space2, parent.width - Theme.space24)
                        height: Math.max(implicitHeight, Theme.controlSm)
                        verticalAlignment: Text.AlignVCenter
                        textStyle: Label.Md
                        tone: view.freeTimes?.shortGood ?? false ? Label.Positive : Label.Soft
                        text: view.freeTimes?.shortText ?? ""
                        wrapMode: Text.Wrap
                    }
                    TextMetrics {
                        id: freeMetrics

                        font: freeLine.font
                        text: freeLine.text
                    }
                    LinkButton {
                        id: findButton

                        objectName: "formFind"
                        small: true
                        strong: true
                        text: view.freeTimes?.openText ?? ""
                        enabled: !view.fixed
                        onClicked: view.find()
                    }
                }
            }

            Row {
                label: "Where"
                trailing: Item {
                    visible: view.form.onlineText.length > 0
                    implicitWidth: visible ? onlineWords.implicitWidth + Theme.space10 + online.width : 0
                    width: implicitWidth
                    height: Theme.control

                    Label {
                        id: onlineWords

                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Md
                        tone: Label.Soft
                        text: view.form.onlineText
                        Accessible.ignored: true
                    }
                    Switch {
                        id: online

                        objectName: "formOnline"
                        x: onlineWords.implicitWidth + Theme.space10
                        text: view.form.onlineText
                        enabled: !view.fixed
                        on: view.form.online
                        onToggleRequested: (on) => view.form.setOnline(on)
                    }
                }

                EventPlace {
                    objectName: "formPlace"
                    // What is said of the place stands right behind it.
                    width: !free.visible ? parent.width
                         : Math.max(Theme.scaled(Theme.eventTimeWidth), Math.min(Math.ceil(contentWidth) + Theme.space8,
                                                                                parent.width - free.width - Theme.space8))
                    form: view.form
                    readOnly: view.fixed
                }
                Item {
                    id: free

                    objectName: "formPlaceFree"
                    visible: view.form.placeNote.length > 0
                    width: freeIcon.width + Theme.space6 + freeWords.implicitWidth
                    height: Theme.control

                    Icon {
                        id: freeIcon

                        anchors.verticalCenter: parent.verticalCenter
                        glyph: view.form.placeGood ? "check" : "warning"
                        color: view.form.placeGood ? Theme.positive : Theme.warning
                    }
                    Label {
                        id: freeWords

                        x: freeIcon.width + Theme.space6
                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Md
                        tone: view.form.placeGood ? Label.Positive : Label.Warning
                        text: view.form.placeNote
                    }
                }
            }

            // What stays one's own also in somebody else's meeting.
            Row {
                label: "Shows as"
                trailing: EventChoice {
                    objectName: "formCategory"
                    flat: true
                    name: "Category"
                    text: view.roomy ? view.form.categoryText : ""
                    spokenName: "Category: " + view.form.categoryText
                    leftPadding: Theme.space10 + (dot.visible ? dot.width : tag.width) + (view.roomy ? Theme.space8 : 0)
                    enabled: !view.form.held && view.form.categories.length > 0
                    choices: view.form.categories
                    onPicked: (index) => view.form.chooseCategory(index)

                    CategoryDot {
                        id: dot

                        visible: view.form.categoryColour.length > 0
                        x: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        colour: view.form.categoryColour
                    }
                    Icon {
                        id: tag

                        x: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        glyph: dot.visible ? "" : "tag"
                    }
                }

                EventChoice {
                    objectName: "formShowsAs"
                    flat: true
                    leftPadding: 0
                    name: "Shows as"
                    text: view.form.showsAsText
                    enabled: !view.form.held && view.form.showsAs.length > 0
                    choices: view.form.showsAs
                    onPicked: (index) => view.form.chooseShowsAs(index)
                }
                EventChoice {
                    objectName: "formReminder"
                    width: Math.min(implicitWidth, parent.width)
                    flat: true
                    name: "Reminder"
                    label: "Reminder"
                    text: view.form.reminderText
                    enabled: !view.form.held
                    choices: view.form.reminders
                    onPicked: (index) => view.form.chooseReminder(index)
                }
            }
        }

        FormatBar {
            id: formatBar

            objectName: "formFormat"
            anchors.top: rows.bottom
            width: body.width
            area: writing.current
            pictures: false
            visible: !view.fixed
            onLinkRequested: writing.openLinkPanel()
        }
        Line {
            visible: formatBar.visible
            anchors.bottom: formatBar.bottom
        }
        ComposeText {
            id: writing

            objectName: "formText"
            anchors.top: formatBar.visible ? formatBar.bottom : rows.bottom
            width: body.width
            height: Math.max(Theme.scaled(Theme.eventTextLeast), body.height - rows.height - formatBar.height)
            bodyName: "Description"
            linkButton: formatBar.linkButton
            draft: view.words
        }
    }

    Loader {
        id: tray

        active: view.files !== null
        visible: steps.firstShown
        width: body.width
        anchors.bottom: parent.bottom
        sourceComponent: EventFiles {
            objectName: "formFiles"
            visible: steps.firstShown && files.count > 0
            files: view.files
            room: view.height
            narrow: !view.roomy
            onEmptied: writing.focusText(Qt.OtherFocusReason)
        }
    }

    // --- When everybody can ---
    FocusScope {
        id: page

        objectName: "formFindPage"
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        width: view.wide ? Theme.scaled(Theme.freeTimesWidth) : parent.width
        height: parent.height - (view.wide ? actionBar.height : 0)
        visible: steps.secondShown

        Keys.onEscapePressed: (event) => {
            event.accepted = view.finding
            if (view.finding)
                view.leaveFinding(false)
        }

        Rectangle {
            anchors.fill: parent
            color: Theme.pane
        }
        Item {
            id: pageBar

            visible: !view.wide
            width: parent.width
            height: visible ? Theme.toolbarHeight : 0

            IconButton {
                id: back

                objectName: "formFindBack"
                x: Theme.space12
                anchors.verticalCenter: parent.verticalCenter
                iconName: "chevron-left"
                text: "Back to the event"
                shortcut: "Esc"
                onClicked: view.leaveFinding(false)
            }
            Label {
                id: place

                anchors.left: back.right
                anchors.leftMargin: Theme.space4
                anchors.verticalCenter: parent.verticalCenter
                tone: Label.Muted
                text: "Event"
            }
            Label {
                anchors.left: place.right
                anchors.leftMargin: Theme.space12
                anchors.right: parent.right
                anchors.rightMargin: Theme.space12
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                text: "When everybody can"
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }
            Line {
                anchors.bottom: parent.bottom
            }
        }
        Loader {
            id: times

            active: view.hasTimes
            anchors.top: pageBar.bottom
            anchors.bottom: pageFoot.top
            width: parent.width
            sourceComponent: EventFreeTimes {
                objectName: "formFreeTimes"
                titled: view.wide
                times: view.freeTimes
                enabled: !view.fixed
            }
        }
        Item {
            id: pageFoot

            visible: view.finding
            anchors.bottom: parent.bottom
            width: parent.width
            height: visible ? Theme.control + 2 * Theme.space10 : 0

            Line {}
            Button {
                id: use

                objectName: "formUseTime"
                x: Theme.space16
                anchors.verticalCenter: parent.verticalCenter
                size: Button.Small
                variant: Button.Primary
                text: "Use this time"
                onClicked: view.leaveFinding(true)
            }
            Label {
                anchors.left: use.right
                anchors.leftMargin: Theme.space12
                anchors.right: parent.right
                anchors.rightMargin: Theme.space16
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Md
                tone: Label.Muted
                text: view.freeTimes?.chosenText ?? ""
                elide: Text.ElideRight
            }
        }
        Rectangle {
            visible: view.wide
            width: Theme.borderWidth
            height: parent.height
            color: Theme.border
        }
    }

    // --- What opens under the fields ---
    PickerPopup {
        id: dayPanel

        property var dates: view.startDay

        function openFor(button: Day, byKeyboard: bool) {
            dates = button.dates
            dates.open()
            openUnder(button, byKeyboard)
        }

        objectName: "formDayPanel"
        name: "Choose a day"
        width: Theme.datePickerWidth
        padding: Theme.space14
        initialFocusItem: monthPicker
        contentItem: DatePicker {
            id: monthPicker

            dates: dayPanel.dates
            onConfirmed: dayPanel.dates.takeDay()
        }

        Connections {
            target: dayPanel.dates

            function onFinished() {
                dayPanel.close()
            }
        }
    }
    RepliesZonePicker {
        id: zonePanel

        objectName: "formZonePanel"
        zones: view.zones
    }
    EventRepeatPanel {
        id: repeatPanel

        repeat: view.repeat
        untilDay: view.untilDay
    }

    // As in the writing window, before a button or a field can take them; a panel or a menu that is open has the keys itself.
    component Key: Shortcut {
        enabled: view.activeFocus && !view.form.held && steps.firstShown
    }
    Key {
        sequences: ["Ctrl+Return", "Ctrl+Enter", "Alt+S"]
        onActivated: view.send()
    }
    Key {
        sequence: "Ctrl+Shift+A"
        onActivated: if (view.attaches) view.form.attachFiles()
    }
    Key {
        enabled: view.activeFocus && view.form.canDiscard && steps.firstShown
        sequence: "Ctrl+Shift+D"
        onActivated: view.discard()
    }

    Accessible.role: Accessible.Pane
    Accessible.name: form.windowTitle
}
