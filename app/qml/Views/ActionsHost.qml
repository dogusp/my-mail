pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Everything the actions open over the main window (DESIGN §3.4, §3.12–§3.14), in one place: the menus,
// the pickers, the palette, the shortcut sheet, the two questions and the label of a drag. The main
// window makes one, over its panes, and tells it where the toolbar's buttons are; the core's
// commands do the rest (`Commands.requested`), whether a key, a menu, a button or the palette ran
// them.
Item {
    id: host

    required property var commands
    required property var actions
    required property var folderPicker
    required property var categoryPicker
    required property var timeChoices
    required property var meetingProposal
    required property var commandPalette
    required property var shortcuts
    required property var messageSource
    // function(command): Item, the toolbar's button for a command, or null when it is not shown.
    required property var anchorFor
    // function(point in this item): int, the folder pane's row under it, -1 for none.
    required property var folderAt
    // Rows of the folder pane that are to show that a drop is taken: -1 for none.
    readonly property alias dropRow: drag.targetRow

    readonly property alias drag: drag
    // Several windows have one of these: the one in front answers the commands.
    property bool listening: true
    // One of the panels has the keys: the window's own shortcuts wait.
    readonly property bool capturing: messageMenu.engaged || folderMenu.engaged || moreMenu.engaged || programMenu.engaged
        || folders.engaged || categories.engaged || ((managementLoader.item as PickersManage)?.engaged ?? false) || times.engaged || proposal.engaged || panel.engaged
        || sheet.engaged || source.engaged || question.engaged
    // What the open menu or panel belongs to; null for one that belongs to nothing on screen.
    readonly property var over: [messageMenu, folderMenu, moreMenu, programMenu, folders, categories, times, proposal]
        .find(panel => panel.engaged) ?? null
    readonly property Item anchor: over === times ? times.anchorItem : over?.parent ?? null
    // It was opened there with the pointer, whatever had the keyboard; with the keyboard it belongs to what had that.
    readonly property bool pointed: over !== null && !over.openedFromKeyboard
    // A command that came from the pointer moves the focus without showing it.
    property bool fromKeyboard: true

    // The menu of the selected messages, at a point of `item` (right-click) or under it (the keys).
    function openMessageMenu(item: Item, at: var, byKeyboard: bool) {
        messageMenu.show(actions.messageEntries(), item, at, byKeyboard, false)
    }

    // The toolbar's More menu.
    function openMoreMenu(button: Item, byKeyboard: bool) {
        moreMenu.show(actions.moreEntries(), button, null, byKeyboard, true)
    }

    // The main menu under its button, their right edges in line; asked for again, it closes.
    readonly property bool mainMenuOpen: programMenu.engaged
    readonly property alias mainMenu: programMenu

    function toggleMainMenu(button: Item, byKeyboard: bool) {
        if (programMenu.engaged) {
            programMenu.close()
            return
        }
        // Where the search covers the header the button is not there: the menu opens under the header then.
        const item = button.visible ? button : button.parent
        const at = button.visible ? Qt.point(item.width, item.height + Theme.space4)
                                  : Qt.point(item.width - Theme.space6, item.height)
        programMenu.show(actions.mainEntries(), item, at, byKeyboard, true)
    }

    // A folder's menu; `row` is its row in `Folders`.
    function openFolderMenu(row: int, item: Item, at: var, byKeyboard: bool) {
        folderMenu.row = row
        folderMenu.show(actions.folderEntries(row), item, at, byKeyboard, false)
    }

    // A right-click on the toolbar's flag: the dates.
    function openFlagDates(button: Item, byKeyboard: bool) {
        times.show("flag", button, byKeyboard)
    }

    // "Change" beside the time a message comes back.
    function openSnoozeTimes(button: Item, byKeyboard: bool) {
        times.show("snooze", button, byKeyboard)
    }

    // "Propose a new time" of the invitation in this row of `reading`, which opens it once the core has
    // the meeting (`propose-time`); without a button it is the palette's.
    property Item proposalAnchor: null
    property bool proposalFromKeyboard: true

    function openProposal(reading: var, row: int, button: Item, byKeyboard: bool) {
        proposalAnchor = button
        proposalFromKeyboard = byKeyboard
        reading.proposeTime(row)
    }

    function runFrom(command: string, byKeyboard: bool) {
        fromKeyboard = byKeyboard
        commands.run(command)
        fromKeyboard = true
    }

    Connections {
        target: host.commands
        enabled: host.listening

        function onRequested(command: string) {
            const anchor = host.anchorFor(command)
            const byKeyboard = host.fromKeyboard
            switch (command) {
            case "move": folders.show("move", anchor, byKeyboard); break
            // In the place of moving, for a message that is a file.
            case "copy-to-folder": folders.show("copy", host.anchorFor("move"), byKeyboard); break
            case "go-to-folder": folders.show("go-to", null, byKeyboard); break
            case "categories": categories.show(anchor, byKeyboard); break
            case "manage-categories": host.manageCategories(byKeyboard); break
            case "flag-date": times.show("flag", anchor, byKeyboard); break
            case "snooze": times.show("snooze", anchor, byKeyboard); break
            case "snooze-date": times.showDate("snooze", anchor, byKeyboard); break
            case "propose-time":
                proposal.show(host.proposalAnchor, host.proposalAnchor ? host.proposalFromKeyboard : byKeyboard, null)
                host.proposalAnchor = null
                break
            case "command-palette": panel.show(); break
            case "shortcuts": sheet.show(byKeyboard); break
            case "view-source": source.show(byKeyboard); break
            }
        }
    }

    Connections {
        target: host.actions
        enabled: host.listening

        // A question, or the answer to the last one gone with its folder or its messages.
        function onAskingChanged() {
            if (host.actions.asking)
                question.openFromKeyboard()
            else
                question.close()
        }
    }

    ActionsMenu {
        id: messageMenu

        objectName: "messageMenu"
        name: host.actions.count > 1 ? "Messages" : "Message"
        leastWidth: host.actions.count > 1 ? Theme.severalMenuWidth : Theme.messageMenuWidth
        onChosen: (command) => host.runFrom(command, openedFromKeyboard)
    }

    ActionsMenu {
        id: moreMenu

        objectName: "moreMenu"
        name: "More actions"
        onChosen: (command) => host.runFrom(command, openedFromKeyboard)
    }

    ActionsMenu {
        id: programMenu

        objectName: "mainMenu"
        name: "Main menu"
        pictures: true
        leastWidth: Theme.mainMenuWidth
        closeKey: Qt.Key_F10
        // A press on its button is the button's: that closes it, instead of opening it once more.
        closePolicy: keeper.leaving ? T.Popup.NoAutoClose : T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent
        onChosen: (command) => host.runFrom(command, openedFromKeyboard)
    }

    ActionsMenu {
        id: folderMenu

        property int row: -1

        objectName: "folderMenu"
        name: "Folder"
        onChosen: (command) => host.actions.runOnFolder(command, row)
    }

    PickersFolder {
        id: folders

        objectName: "folderPicker"
        picker: host.folderPicker
    }

    PickersCategories {
        id: categories

        objectName: "categoryPicker"
        picker: host.categoryPicker
        onManageRequested: host.manageCategories(openedFromKeyboard)
    }

    // Built when it is wanted first: most starts of my-mail end without it.
    Loader {
        id: managementLoader

        active: false
        sourceComponent: Component {
            PickersManage {
                objectName: "manageCategories"
                picker: host.categoryPicker
            }
        }
    }

    function manageCategories(byKeyboard: bool) {
        managementLoader.active = true
        const dialog = managementLoader.item as PickersManage
        dialog.show(byKeyboard)
    }

    PickersTimes {
        id: times

        objectName: "timePicker"
        picker: host.timeChoices
    }

    PickersProposal {
        id: proposal

        proposal: host.meetingProposal
    }

    PalettePanel {
        id: panel

        objectName: "commandPalette"
        commandPalette: host.commandPalette
        commands: host.commands
    }

    PaletteShortcuts {
        id: sheet

        objectName: "shortcutSheet"
        shortcuts: host.shortcuts
    }

    ActionsSource {
        id: source

        objectName: "messageSource"
        source: host.messageSource
    }

    ConfirmDialog {
        id: question

        objectName: "question"
        property bool answered: false

        title: host.actions.questionTitle
        message: host.actions.questionText
        actionText: host.actions.questionAction
        onAboutToShow: answered = false
        onConfirmed: {
            answered = true
            host.actions.answer(true)
        }
        // Cancel, Esc, or the window took it away: nothing is deleted. `confirmed` comes after it
        // has begun to close, so this waits until it has.
        onClosed: if (!answered) host.actions.answer(false)
    }

    ActionsDrag {
        id: drag

        objectName: "drag"
        anchors.fill: parent
        actions: host.actions
        folderAt: host.folderAt
    }
}
