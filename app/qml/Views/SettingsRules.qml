pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Rules (DESIGN §3.42): one account at a time, its rules in the order they are gone through, and
// where they run. The core (`Rules`, ARCHITECTURE §9.13) has the rows, every sentence, and what can be done with
// each; the editor opens over it (`RulesHost`).
//
// Keys: the list is one Tab stop. Up and Down go through the rules, Alt+Up and Alt+Down move the current one,
// Space switches it, Enter edits it (one that is locked shows its menu), Menu and Shift+F10 open its menu, Delete
// deletes it. Tab from a row reaches its More button and its switch.
SettingsPage {
    id: page

    required property var rules
    readonly property alias list: listControl
    readonly property alias menu: ruleMenu
    readonly property alias where: whereNote
    readonly property alias losses: lossesNote
    // While a row is dragged: the row and where it would land (-1 when nothing is dragged).
    property int dragFrom: -1
    property int dropIndex: -1

    title: "Rules"
    spacing: Theme.space12

    Component.onCompleted: rules.open()
    Component.onDestruction: rules.close()

    function move(from: int, to: int) {
        const item = rows.itemAtIndex(from) as RulesRow
        if (!item || to < 0 || to >= rows.count || from === to || !item.canMove)
            return
        rules.moveRule(from, to)
        rows.currentIndex = to
    }

    function openMenu(row: int, point: var, fromKeyboard: bool) {
        const item = rows.itemAtIndex(row) as RulesRow
        if (!item)
            return
        rows.currentIndex = row
        ruleMenu.row = row
        ruleMenu.item = item
        ruleMenu.point = point
        placeMenu()
        if (fromKeyboard)
            ruleMenu.openFromKeyboard()
        else
            ruleMenu.open()
    }

    // Under the More button or where it was asked for; again when the window gets narrow or wide under it.
    function placeMenu() {
        const item = ruleMenu.item
        if (!item)
            return
        const point = ruleMenu.point
        const from = point ? item : item.moreButton
        const at = point ? from.mapToItem(page.contentItem, Math.min(point.x, from.width), point.y)
                         : from.mapToItem(page.contentItem, from.width - ruleMenu.width, from.height + Theme.space4)
        ruleMenu.x = at.x
        ruleMenu.y = at.y
    }

    onWidthChanged: if (ruleMenu.visible) Qt.callLater(page.placeMenu)

    Connections {
        target: page.rules

        function onAnnouncement(text: string) {
            page.Accessible.announce(text)
        }
    }

    // The account, and a new rule; under each other where there is no room for both.
    Item {
        id: top

        readonly property bool stacked: accounts.visible
            && accounts.implicitWidth + Theme.space12 + add.implicitWidth > width

        width: parent.width
        implicitHeight: stacked ? accounts.height + Theme.space8 + add.height : Math.max(accounts.height, add.height)

        DropDown {
            id: accounts

            objectName: "ruleAccounts"
            visible: page.rules.accountTitles.length > 1
            width: Math.min(implicitWidth, parent.width)
            name: "Account"
            choices: page.rules.accountTitles
            currentIndex: page.rules.account
            menuLeft: true
            onChosen: (index) => page.rules.selectAccount(index)
        }

        Button {
            id: add

            objectName: "newRule"
            x: parent.stacked ? 0 : parent.width - width
            y: parent.stacked ? accounts.height + Theme.space8 : 0
            variant: Button.Primary
            size: Button.Small
            text: "New rule…"
            enabled: page.rules.canAdd
            onClicked: page.rules.newRule()
        }
    }

    NoticeBar {
        objectName: "rulesNotice"
        width: parent.width
        visible: page.rules.noticeKind.length > 0
        iconName: page.rules.noticeKind === "offline" ? "offline" : page.rules.noticeKind === "forbidden" ? "lock"
                                                                                                          : "warning"
        iconColor: page.rules.noticeKind === "offline" || page.rules.noticeKind === "forbidden" ? Theme.muted
                                                                                                : Theme.warning
        message: page.rules.notice
        actionText: page.rules.noticeKind === "refused" || page.rules.noticeKind === "failed" ? "Try again" : ""
        otherText: page.rules.noticeKind === "refused" ? "Edit" : ""
        onActed: page.rules.tryAgain()
        onOtherActed: page.rules.editRefused()
    }

    // --- Nothing to show yet, or at all ------------------------------------------------------------

    Column {
        objectName: "rulesReading"
        visible: page.rules.state === "reading"
        width: parent.width
        topPadding: Theme.space12
        spacing: Theme.space14

        Repeater {
            model: [0.48, 0.70, 0.62]

            PlaceholderBar {
                required property real modelData

                part: modelData
                space: page.column.width
                height: Theme.space12
            }
        }

        Accessible.role: Accessible.StatusBar
        Accessible.name: page.rules.pageTitle
        onVisibleChanged: if (visible) Accessible.announce(page.rules.pageTitle)
    }

    EmptyPicture {
        objectName: "rulesPage"
        visible: page.rules.state === "none" || page.rules.state === "failed"
        width: parent.width
        height: visible ? Math.max(Theme.scaled(Theme.settingWordsLeast), page.room / 2) : 0
        glyph: page.rules.state === "failed" ? "error" : "sort"
        title: page.rules.pageTitle
        note: page.rules.pageNote
        action: page.rules.state === "failed" ? "Try again" : page.rules.canAdd ? "New rule…" : ""
        actionSize: Button.Small
        onActed: {
            if (page.rules.state === "failed")
                page.rules.tryAgain()
            else
                page.rules.newRule()
        }
    }

    // --- The rules ---------------------------------------------------------------------------------

    // One Tab stop: this control takes the focus and the keys, the rows draw it.
    T.Control {
        id: listControl

        objectName: "ruleList"
        visible: page.rules.state === "rules"
        width: parent.width
        implicitHeight: rows.contentHeight + Theme.borderWidth
        focusPolicy: Qt.StrongFocus
        padding: 0

        background: Item {
            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
        }

        contentItem: ListView {
            id: rows

            objectName: "ruleRows"
            topMargin: Theme.borderWidth
            model: page.rules
            interactive: false
            keyNavigationEnabled: false
            highlightFollowsCurrentItem: false
            boundsBehavior: Flickable.StopAtBounds
            // Every rule is there at once: the page scrolls, not the list.
            cacheBuffer: 4 * Theme.ruleRow * Math.max(1, count)
            onCountChanged: Qt.callLater(rows.keepACurrentRow)
            onCurrentItemChanged: if (listControl.activeFocus && currentItem) page.bringIntoSight(currentItem)

            function keepACurrentRow() {
                rows.currentIndex = rows.count > 0 ? Math.max(0, Math.min(rows.currentIndex, rows.count - 1)) : -1
            }

            delegate: RulesRow {
                width: rows.width
                listFocused: listControl.activeFocus
                focusShown: listControl.visualFocus
                onPressed: {
                    rows.currentIndex = index
                    listControl.forceActiveFocus(Qt.MouseFocusReason)
                    listControl.focusReason = Qt.MouseFocusReason
                }
                onEditRequested: if (canEdit) page.rules.edit(index)
                onMenuRequested: (point) => page.openMenu(index, point, false)
                onMenuKeyed: page.openMenu(index, null, true)
                onSwitchRequested: (on) => page.rules.setOn(index, on)
                onDragStarted: {
                    page.dragFrom = index
                    page.dropIndex = index
                }
                onDragMoved: (at) => page.dropIndex = at
                onDragFinished: {
                    const from = page.dragFrom
                    const to = page.dropIndex
                    page.dragFrom = -1
                    page.dropIndex = -1
                    page.move(from, to)
                }
            }

            // Where a dragged rule will land.
            Rectangle {
                objectName: "ruleDropLine"
                visible: page.dragFrom >= 0 && page.dropIndex >= 0 && page.dropIndex !== page.dragFrom
                z: 2
                width: rows.width
                height: Theme.focusRingWidth
                color: Theme.accent
                y: {
                    const target = rows.itemAtIndex(page.dropIndex)
                    if (!target)
                        return 0
                    return (page.dropIndex > page.dragFrom ? target.y + target.height : target.y) - height / 2
                }
            }
        }

        // What a key does is the core's to say (`PLACE_KEYS`); false where the rule can't have it done.
        function run(action: string, at: int, row: RulesRow, again: bool): bool {
            switch (action) {
            case "up": page.move(at, row.canMoveUp ? at - 1 : at); return true
            case "down": page.move(at, row.canMoveDown ? at + 1 : at); return true
            case "switch":
                if (row.canSwitch && !again)
                    page.rules.setOn(at, !row.isOn)
                return row.canSwitch
            case "delete":
                // A key held down deletes one, not one after the other.
                if (row.canDelete && !again)
                    page.rules.remove(at)
                return row.canDelete
            case "edit":
                if (row.canEdit && !again)
                    page.rules.edit(at)
                return row.canEdit
            }
            return false
        }

        Keys.onPressed: (event) => {
            const at = rows.currentIndex
            const row = rows.currentItem as RulesRow
            if (!row)
                return
            const action = Session.placeAction("rules", event.key, event.modifiers)
            if (action !== "" && run(action, at, row, event.isAutoRepeat)) {
                event.accepted = true
                return
            }
            if (event.key === Qt.Key_Up)
                rows.currentIndex = Math.max(0, at - 1)
            else if (event.key === Qt.Key_Down)
                rows.currentIndex = Math.min(rows.count - 1, at + 1)
            else if (event.key === Qt.Key_Home)
                rows.currentIndex = 0
            else if (event.key === Qt.Key_End)
                rows.currentIndex = rows.count - 1
            else if (event.key === Qt.Key_Menu || event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier) || OwnKeys.enter(event))
                page.openMenu(at, null, true)
            else
                return
            event.accepted = true
        }

        Accessible.role: Accessible.List
        Accessible.name: "Rules"
    }

    Column {
        width: parent.width
        visible: page.rules.state === "rules" || page.rules.state === "none"
        spacing: Theme.space4

        Label {
            objectName: "rulesFoot"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: page.rules.foot
        }

        Label {
            objectName: "rulesOffNote"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: page.rules.offNote
        }

        LinkButton {
            id: whereButton

            objectName: "rulesWhere"
            small: true
            text: "Where do rules run?"
            onClicked: whereNote.openUnder(whereButton, visualFocus)
        }
    }

    // What Microsoft doesn't show, always.
    Column {
        objectName: "rulesHidden"
        visible: page.rules.server === "microsoft"
        width: parent.width
        spacing: Theme.space4

        Label {
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: "Rules that are switched off in Outlook, or are for mail you send, aren't shown here. Changing a rule can delete them."
        }

        LinkButton {
            objectName: "rulesReadMore"
            small: true
            text: "Read more"
            onClicked: visualFocus ? lossesNote.openFromKeyboard() : lossesNote.openFromPointer()
        }
    }

    RulesWhere {
        id: whereNote
    }

    RulesWarning {
        id: lossesNote

        objectName: "rulesLosses"
        asks: false
    }

    Menu {
        id: ruleMenu

        property int row: -1
        property RulesRow item: null
        // Where in the row it was asked for with the pointer, or null.
        property var point: null

        objectName: "ruleMenu"
        name: "Rule"
        parent: page.contentItem

        MenuItem {
            objectName: "menuEditRule"
            text: "Edit"
            enabled: ruleMenu.item?.canEdit ?? false
            onTriggered: page.rules.edit(ruleMenu.row)
        }

        MenuItem {
            objectName: "menuRunRule"
            text: "Run now on the Inbox…"
            enabled: ruleMenu.item?.canRun ?? false
            onTriggered: page.rules.runNow(ruleMenu.row)
        }

        MenuItem {
            objectName: "menuRuleUp"
            text: "Move up"
            shortcut: "Alt+Up"
            enabled: ruleMenu.item?.canMoveUp ?? false
            onTriggered: page.move(ruleMenu.row, ruleMenu.row - 1)
        }

        MenuItem {
            objectName: "menuRuleDown"
            text: "Move down"
            shortcut: "Alt+Down"
            enabled: ruleMenu.item?.canMoveDown ?? false
            onTriggered: page.move(ruleMenu.row, ruleMenu.row + 1)
        }

        MenuSeparator {}

        MenuItem {
            objectName: "menuDeleteRule"
            text: "Delete"
            shortcut: "Delete"
            destructive: true
            enabled: ruleMenu.item?.canDelete ?? false
            onTriggered: page.rules.remove(ruleMenu.row)
        }
    }
}
