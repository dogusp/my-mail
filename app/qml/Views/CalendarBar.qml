pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The bar over the calendar's views (DESIGN §3.27, "The view bar"): Today, Earlier and Later, what is shown, the five views and
// More. Where the views don't fit beside the title they are one button with a menu.
Item {
    id: bar

    required property var calendar
    // The window has one pane at a time (§3.44).
    property bool narrow: false

    // What other parts of the calendar show.
    signal dateRequested(Item button, bool byKeyboard)
    signal zoneRequested(Item button, bool byKeyboard)
    signal settingsRequested()

    readonly property list<string> views: ["day", "work-week", "week", "month", "agenda"]
    readonly property list<string> names: ["Day", "Work week", "Week", "Month", "Agenda"]
    readonly property int viewIndex: Math.max(0, views.indexOf(calendar.view))
    readonly property real leftWidth: today.width + earlier.width + later.width + Theme.space12 + Theme.space4
    readonly property bool folded: narrow
        || width < leftWidth + title.implicitWidth + week.shownWidth + group.lineWidth + more.width + 2 * Theme.space12
                   + 3 * Theme.space8

    implicitHeight: Theme.viewBarHeight

    Rectangle {
        anchors.fill: parent
        color: Theme.window
    }
    Rectangle {
        y: parent.height - height
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }

    Button {
        id: today

        objectName: "calendarToday"
        x: Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        text: "Today"
        shortcut: "Ctrl+T"
        onClicked: bar.calendar.goToday()
    }
    IconButton {
        id: earlier

        objectName: "calendarEarlier"
        anchors.left: today.right
        anchors.leftMargin: Theme.space6
        anchors.verticalCenter: parent.verticalCenter
        iconName: "chevron-left"
        text: "Earlier"
        shortcut: "Ctrl+Left"
        onClicked: bar.calendar.go(-1)
    }
    IconButton {
        id: later

        objectName: "calendarLater"
        anchors.left: earlier.right
        anchors.leftMargin: Theme.space2
        anchors.verticalCenter: parent.verticalCenter
        iconName: "chevron-right"
        text: "Later"
        shortcut: "Ctrl+Right"
        onClicked: bar.calendar.go(1)
    }

    Label {
        id: title

        objectName: "calendarTitle"
        readonly property real room: Math.max(0, (bar.folded ? viewButton.x : group.x) - x - Theme.space8)

        anchors.left: later.right
        anchors.leftMargin: Theme.space10
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(Math.ceil(implicitWidth), room)
        textStyle: Label.Title
        text: bar.calendar.titleText
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
    }
    Label {
        id: week

        objectName: "calendarWeek"
        readonly property real shownWidth: text.length > 0 ? implicitWidth + Theme.space8 : 0

        visible: text.length > 0 && !title.truncated && shownWidth <= title.room - title.width
        anchors.left: title.right
        anchors.leftMargin: Theme.space8
        anchors.baseline: title.baseline
        textStyle: Label.Md
        tone: Label.Muted
        text: bar.calendar.weekText
    }

    OptionGroup {
        id: group

        objectName: "calendarViews"
        anchors.right: more.left
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        visible: !bar.folded
        spacing: Theme.space4
        labels: bar.names
        currentIndex: bar.viewIndex
        onChosen: (index) => bar.calendar.showView(bar.views[index])

        Accessible.name: "View"
    }
    Button {
        id: viewButton

        objectName: "calendarViewButton"
        anchors.right: more.left
        anchors.rightMargin: Theme.space4
        anchors.verticalCenter: parent.verticalCenter
        visible: bar.folded
        iconName: "chevron-down"
        text: bar.names[bar.viewIndex]
        onClicked: viewMenu.openAt(viewButton, visualFocus)

        Accessible.name: "View: " + text
        Accessible.role: Accessible.ButtonMenu
    }
    IconButton {
        id: more

        objectName: "calendarMoreButton"
        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        iconName: "more"
        text: "More"
        onClicked: moreMenu.openAt(more, visualFocus)

        Accessible.role: Accessible.ButtonMenu
    }

    component BarMenu: Menu {
        width: Math.max(Theme.viewMenuWidth, implicitWidth)

        function openAt(button: Item, byKeyboard: bool) {
            parent = button
            x = button.width - width
            y = button.height + Theme.space6
            if (byKeyboard)
                openFromKeyboard()
            else
                open()
        }
    }

    BarMenu {
        id: viewMenu

        objectName: "calendarViewMenu"
        name: "View"

        Instantiator {
            model: bar.names
            onObjectAdded: (index, object) => viewMenu.insertItem(index, object as Item)
            onObjectRemoved: (index, object) => viewMenu.removeItem(object as Item)

            delegate: MenuItem {
                required property int index
                required property string modelData

                objectName: "view-" + bar.views[index]
                text: modelData
                shortcut: "Ctrl+Alt+" + (index + 1)
                markable: true
                marked: index === bar.viewIndex
                onTriggered: bar.calendar.showView(bar.views[index])
            }
        }
    }

    BarMenu {
        id: moreMenu

        objectName: "calendarMoreMenu"
        name: "More"

        MenuItem {
            objectName: "more-date"
            text: "Go to a date…"
            shortcut: "Ctrl+G"
            onTriggered: bar.dateRequested(more, moreMenu.openedFromKeyboard)
        }
        MenuSeparator {}
        MenuItem {
            objectName: "more-taller"
            text: "Taller hours"
            shortcut: "Ctrl++"
            enabled: bar.calendar.canGrow
            onTriggered: bar.calendar.tallerHours(1)
        }
        MenuItem {
            objectName: "more-lower"
            text: "Lower hours"
            shortcut: "Ctrl+-"
            enabled: bar.calendar.canShrink
            onTriggered: bar.calendar.tallerHours(-1)
        }
        MenuSeparator {}
        MenuItem {
            objectName: "more-weeks"
            text: "Week numbers"
            markable: true
            marked: bar.calendar.weekNumbers
            onTriggered: bar.calendar.setWeekNumbers(!bar.calendar.weekNumbers)
        }
        MenuItem {
            objectName: "more-zone"
            text: "Second time zone…"
            onTriggered: bar.zoneRequested(more, moreMenu.openedFromKeyboard)
        }
        MenuSeparator {}
        MenuItem {
            objectName: "more-settings"
            text: "Calendar settings…"
            onTriggered: bar.settingsRequested()
        }
    }
}
