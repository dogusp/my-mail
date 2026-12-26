pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The whole of an event (DESIGN §3.28): in its own window with the people beside it, and beside the agenda (§3.15) with the people
// under it. The core (`details`) writes everything and says what can be done. The titles, names and words are what others wrote:
// plain text, never markup.
FocusScope {
    id: page

    required property var details
    // The people and the settings have a column of their own, where there is room for one.
    property bool aside: false
    // It stands in the place of a list: the list's name, for the way back to it.
    property string backTo
    readonly property bool leaving: backTo.length > 0
    readonly property bool parted: aside && width >= Theme.eventAsideWidth * 2
    readonly property bool shown: details.state === "event"
    readonly property real sideWidth: parted ? Theme.scaled(Theme.eventAsideWidth) : 0

    // Whether the name of somebody invited opens the small card (DESIGN §3.38).
    property bool opensPeople: false
    signal personRequested(string address, string name, Item place, Item asker, bool byKeyboard)
    signal menuRequested(string id, Item button, bool byKeyboard)
    // Another time was asked for here, before the core hears of it.
    signal proposeAsked()

    function act(id: string) {
        if (id === "propose")
            proposeAsked()
        details.act(id)
    }
    signal backRequested()

    // What was pressed last: a question about it opens there.
    property Item lastButton: null
    property bool lastByKeyboard: false

    // The first button may answer the organiser, and the bar's may delete: neither takes a press that was meant for what was before.
    function focusPage(reason: int) {
        if (shown)
            (actions.firstHold ?? toolbar.stopHold)?.rest()
        const next = shown ? actions.first ?? toolbar.stop ?? scroller : restingPlace
        next.forceActiveFocus(reason)
    }

    // What had the keyboard isn't shown any more: another event was chosen, or it is gone.
    readonly property Item focusItem: Window.activeFocusItem
    readonly property bool focusHidden: visible && activeFocus && (focusItem === page || !(focusItem?.visible ?? true))
    onFocusHiddenChanged: if (focusHidden) Qt.callLater(page.passKeysOn)
    function passKeysOn() {
        if (page.focusHidden)
            page.focusPage(Qt.OtherFocusReason)
    }

    Keys.onEscapePressed: (event) => {
        event.accepted = leaving
        if (leaving)
            page.backRequested()
    }

    // Beside the people it is the window's own ground.
    Rectangle {
        anchors.fill: parent
        color: page.aside ? Theme.window : Theme.pane
    }

    RestingPlace {
        id: restingPlace

        objectName: "eventNothing"
        anchors.fill: parent
        visible: !page.shown
        words: nothing.text
    }
    Label {
        id: nothing

        objectName: "eventNothingWords"
        visible: !page.shown
        x: Theme.space40
        width: Math.max(0, parent.width - 2 * x)
        y: Math.max(0, Math.round((parent.height - Theme.emptyStateLift - height) / 2))
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        textStyle: Label.Lg
        weight: Theme.weightMedium
        text: page.details.state === "gone" ? "This meeting isn't in your calendar any more."
             // In its own window nothing can be selected: the event is only on its way.
             : page.aside ? "" : "Select a meeting to see its details"
    }

    IconButton {
        id: back

        objectName: "eventBack"
        visible: page.leaving
        x: Theme.space12
        y: Math.round((Theme.toolbarHeight - height) / 2)
        z: 1
        iconName: "chevron-left"
        text: "Back to " + page.backTo
        shortcut: "Esc"
        onClicked: page.backRequested()
    }
    ToolbarPlace {
        id: place

        x: back.x + back.width
        y: back.y
        // The results have no short name.
        text: page.backTo === "Agenda" ? page.backTo : ""
        room: page.width
    }
    EventToolbar {
        id: toolbar

        objectName: "eventToolbar"
        visible: page.shown
        x: !page.leaving ? 0 : place.visible ? place.x + place.width - inset : back.x + back.width
        width: parent.width - x
        height: implicitHeight
        name: "Event"
        entries: page.details.foot
        onChosen: (id, button, byKeyboard) => {
            page.lastButton = button
            page.lastByKeyboard = byKeyboard
            if (id === "more" || id === "categories")
                page.menuRequested(id, button, byKeyboard)
            else
                page.act(id)
        }

        Rectangle {
            x: -toolbar.x
            width: page.width
            height: Theme.borderWidth
            anchors.bottom: parent.bottom
            color: Theme.border
        }
    }

    // Another event starts at its top.
    Connections {
        target: page.details

        function onReplaced() {
            scroller.toTop()
            besideIt.toTop()
        }
    }

    KeyScroller {
        id: scroller

        visible: page.shown
        objectName: "eventScroller"
        objectBase: "event"
        anchors.top: toolbar.bottom
        anchors.bottom: parent.bottom
        width: parent.width - page.sideWidth
        Accessible.role: Accessible.Pane
        Accessible.name: page.details.spokenName

        CalendarNotice {
            width: parent.width
            notice: page.details.notice
            onPane: !page.aside
            onChosen: (id) => page.act(id)
        }
        AnyScriptLabel {
            objectName: "eventPageTitle"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.TitleLg
            text: page.details.title
            font.strikeout: page.details.struck
            Accessible.role: Accessible.Heading
        }
        EventCategories {
            // In its own window it stands among the settings.
            visible: !page.aside && categories.length > 0
            width: parent.width
            categories: page.details.categories
        }
        CalendarFacts {
            objectName: "eventFacts"
            width: parent.width
            facts: page.details.facts
        }
        CalendarActions {
            id: actions

            objectName: "eventActions"
            visible: page.details.actions.length > 0
            width: parent.width
            size: Button.Regular
            actions: page.details.actions
            onChosen: (id) => page.act(id)
        }
        CalendarProposal {
            width: Math.min(parent.width, Theme.scaled(Theme.quickLookWidth))
            proposal: page.details.proposal
            onChosen: (id) => page.act(id)
        }
        Loader {
            width: parent.width
            active: !page.parted
            visible: active && page.details.peopleText.length > 0
            sourceComponent: people
        }
        AnyScriptLabel {
            objectName: "eventDescription"
            visible: text.length > 0
            width: Math.min(parent.width, Math.round(Theme.bodyMaxWidth * Theme.textScale))
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            tone: Label.Soft
            text: page.details.description
        }
        Flow {
            objectName: "eventFiles"
            visible: page.details.files.length > 0
            width: parent.width
            spacing: Theme.space10

            Repeater {
                // By their number: the list is a new one with each step of a download, and a card with the keyboard would go with it.
                model: page.details.files.length

                ReadingAttachment {
                    required property int index
                    readonly property var file: page.details.files[index] ?? ({ name: "", note: "", status: "", progress: 0 })

                    objectName: "eventFile" + index
                    width: Math.min(implicitWidth, parent.width)
                    name: file.name
                    note: file.note
                    status: file.status
                    progress: file.progress
                    onOpenRequested: page.details.openFile(index)
                    onSaveRequested: page.details.saveFile(index)
                    onRetryRequested: page.details.retryFile(index)
                }
            }
        }
        Loader {
            width: parent.width
            active: !page.parted && page.aside
            visible: active
            sourceComponent: settings
        }
    }

    KeyScroller {
        id: besideIt

        objectName: "eventAside"
        objectBase: "eventAside"
        visible: page.shown && page.parted
        anchors.top: toolbar.bottom
        anchors.bottom: parent.bottom
        anchors.right: parent.right
        width: page.sideWidth
        beside: Theme.space18
        above: Theme.space14
        ground: Theme.pane
        Accessible.role: Accessible.Pane
        Accessible.name: "People and settings"

        Loader {
            width: parent.width
            active: page.parted
            visible: active && page.details.peopleText.length > 0
            sourceComponent: people
        }
        Rectangle {
            visible: page.details.peopleText.length > 0
            width: parent.width
            height: Theme.borderWidth
            color: Theme.border
        }
        Loader {
            width: parent.width
            active: page.parted
            sourceComponent: settings
        }
    }
    Rectangle {
        visible: page.shown && page.parted
        anchors.top: toolbar.bottom
        anchors.bottom: parent.bottom
        x: parent.width - page.sideWidth
        width: Theme.borderWidth
        color: Theme.border
    }

    Component {
        id: people

        EventPeople {
            objectName: "eventPeople"
            details: page.details
            opensPeople: page.opensPeople
            onPersonRequested: (address, name, place, asker, byKeyboard) => page.personRequested(address, name, place, asker, byKeyboard)
        }
    }
    Component {
        id: settings

        // Calendar, Shows as, Reminder, Category.
        Column {
            objectName: "eventSettings"
            spacing: Theme.space10

            Repeater {
                model: page.details.rows

                Item {
                    id: setting

                    required property var modelData
                    readonly property real valueX: Theme.textMd * 6

                    objectName: "setting-" + modelData.label
                    width: parent?.width ?? 0
                    implicitHeight: value.height

                    Label {
                        width: setting.valueX - Theme.space8
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: setting.modelData.label
                        elide: Text.ElideRight
                        Accessible.ignored: true
                    }
                    CalendarMark {
                        x: setting.valueX
                        y: Math.round((Theme.textMdLine - height) / 2)
                        visible: shape.length > 0
                        shape: setting.modelData.shape ?? ""
                        colour: setting.modelData.colour ?? ""
                    }
                    CategoryDot {
                        x: setting.valueX
                        y: Math.round((Theme.textMdLine - height) / 2)
                        visible: (setting.modelData.dot ?? "").length > 0
                        colour: setting.modelData.dot ?? ""
                    }
                    AnyScriptLabel {
                        id: value

                        x: setting.valueX + (setting.modelData.shape || setting.modelData.dot ? Theme.space16 : 0)
                        width: parent.width - x
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        text: setting.modelData.value
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }

                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.label + ": " + modelData.value
                }
            }
        }
    }

    Connections {
        target: page.details

        function onAnnouncement(text: string) {
            if (page.visible)
                page.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Event"
}
