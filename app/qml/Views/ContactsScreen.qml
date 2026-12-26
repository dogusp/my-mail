pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The contacts where the message list and the reading pane are (DESIGN §3.37, §3.44): the list and the person beside it, or one of the two in
// a narrow window. What opens over them is here too: the form, "Groups…", "Add people…" and "Are these the same person?".
//
// The keys of §4.5 act here while nothing in it takes them first.
FocusScope {
    id: screen

    // The core's `Contacts`, `ContactDetails`, `ContactForm`, `ContactGroups`, `GroupPeople` and `ContactTwins`.
    required property var contacts
    required property var details
    required property var form
    required property var groups
    required property var people
    required property var twins
    // One pane at a time.
    property bool narrow: false
    property real listWidth: Theme.listPaneWidth
    // The contacts are what the window shows. What opens over them comes also over mail ("Edit" in the small card), so the view itself
    // stays.
    property bool shown: true
    // A menu over the window belongs to the person: that stays when the window gets narrow.
    property bool keptByMenu: false

    readonly property alias list: listPart
    readonly property alias person: personPart
    // Where the keyboard goes from the search field.
    readonly property Item start: listPart.start
    readonly property bool canGoBack: steps.canGoBack

    signal newContactRequested()
    // The line between the list and the person was moved.
    signal listWidthMoved(real size)

    readonly property real widest: Math.max(Theme.listPaneMin, Math.min(Theme.listPaneMax, width - Theme.readingPaneMin))

    function focusBody(reason: int) {
        if (steps.firstShown)
            listPart.focusList(reason)
        else
            personPart.focusPage(reason)
    }
    // On the list, also when the person covers it.
    function showList(reason: int) {
        if (!steps.back(reason))
            listPart.focusList(reason)
    }
    // The list shows other people now; the keyboard stays where it is.
    function leavePerson() {
        steps.reset()
    }
    function focusList(reason: int) {
        listPart.focusList(reason)
    }
    function focusPerson(reason: int) {
        personPart.focusPage(reason)
    }
    function openPerson(byKeyboard: bool) {
        steps.open(null, byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }
    // From the person to the list, which takes the person's place where there is room for one of them.
    function goBack(reason: int): bool {
        if (steps.back(reason))
            return true
        if (!personPart.activeFocus)
            return false
        listPart.focusList(reason)
        return true
    }

    PaneSteps {
        id: steps

        narrow: screen.narrow
        area: screen
        secondPart: personPart
        onSecond: screen.keptByMenu
        onSecondEntered: (reason) => personPart.focusPage(reason)
        onFirstEntered: (reason) => listPart.focusList(reason)
    }

    // The keyboard goes on to what is there now: to the page's first button, or to the list when nobody is shown.
    function passKeysOn() {
        if (!personPart.keysLost)
            return
        const reason = personPart.byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason
        if (personPart.shown)
            personPart.focusPage(reason)
        else
            goBack(reason)
    }

    readonly property bool onScreen: shown && visible
    enabled: shown
    onOnScreenChanged: contacts.setShown(onScreen)
    Component.onCompleted: if (onScreen) contacts.setShown(true)
    Component.onDestruction: if (onScreen) contacts.setShown(false)

    Rectangle {
        anchors.fill: parent
        visible: screen.shown
        color: Theme.pane
    }

    ContactsList {
        id: listPart

        objectName: "contactsPane"
        width: screen.narrow ? parent.width : Math.min(screen.listWidth, screen.widest)
        height: parent.height
        visible: screen.shown && steps.firstShown
        focus: visible
        contacts: screen.contacts
        onPersonRequested: (byKeyboard) => {
            if (byKeyboard || screen.narrow)
                screen.openPerson(byKeyboard)
        }
        onMenuRequested: (item, at, byKeyboard) => menu.show(screen.contacts.menu, item, at, byKeyboard, false)
    }
    ContactPage {
        id: personPart

        objectName: "contactPage"
        x: screen.narrow ? 0 : listPart.width + Theme.splitterLine
        width: parent.width - x
        height: parent.height
        visible: screen.shown && steps.secondShown
        focus: visible && !listPart.visible
        details: screen.details
        narrow: screen.narrow
        placeName: screen.contacts.title
        onBackRequested: (reason) => screen.goBack(reason)
        onKeysLostChanged: if (keysLost) Qt.callLater(screen.passKeysOn)
    }
    Splitter {
        objectName: "contactsSplitter"
        visible: screen.shown && !screen.narrow
        x: listPart.width - Math.floor(width / 2)
        height: parent.height
        size: listPart.width
        minimum: Theme.listPaneMin
        maximum: screen.widest
        initial: Theme.listPaneWidth
        name: "Contact list width"
        onMoved: (size) => screen.listWidthMoved(size)
    }

    // --- What opens over them ---

    ActionsMenu {
        id: menu

        objectName: "contactsMenu"
        name: "Contact"
        onChosen: (id) => screen.contacts.runMenu(id)
    }
    // Built when it is wanted first: most starts of my-mail end without it.
    Loader {
        id: formLoader

        active: false
        sourceComponent: Component {
            ContactFormDialog {
                form: screen.form
            }
        }
    }
    ContactGroupsPanel {
        id: groupsPanel

        picker: screen.groups
    }
    ContactPeoplePanel {
        id: peoplePanel

        picker: screen.people
    }
    ContactTwinsDialog {
        id: twinsDialog

        twins: screen.twins
    }

    // The keyboard asked for it, so it shows where it is.
    function askedByKeys(): bool {
        const now = Window.activeFocusItem as T.Control
        return now?.visualFocus ?? false
    }
    function showForm() {
        const byKeys = askedByKeys()
        formLoader.active = true
        const dialog = formLoader.item as ContactFormDialog
        dialog.show(byKeys)
    }

    Connections {
        target: screen.details

        function onEditRequested() {
            screen.showForm()
        }
        function onGroupsRequested() {
            groupsPanel.show(personPart.personPlace(), screen.askedByKeys())
        }
        function onPeopleRequested() {
            peoplePanel.show(personPart.personPlace(), screen.askedByKeys())
        }
        function onTwinsRequested() {
            twinsDialog.show(screen.askedByKeys())
        }
        // The person was deleted: the list again.
        function onFinished() {
            screen.goBack(personPart.byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
        }
    }

    // --- The keys (§4.5) ---

    // What a key does is the core's to say (`PLACE_KEYS`), as in the calendar.
    function actionOf(event: var): string {
        return Session.placeAction("contacts", event.key, event.modifiers)
    }

    function run(action: string): bool {
        if (action === "new-contact") {
            newContactRequested()
            return true
        }
        if (!personPart.shown || screen.contacts.markedCount !== 0)
            return false
        // Whom one looks at: the row in the list can be another one.
        switch (action) {
        case "write": details.act("write"); return true
        case "edit": details.act(personPart.isGroup ? "rename" : "edit"); return true
        case "delete": details.act(personPart.isGroup ? "delete-group" : "delete"); return true
        }
        return false
    }

    function pressKey(event: var): bool {
        const held = event.modifiers & ~Qt.KeypadModifier
        if (held === Qt.NoModifier && event.key === Qt.Key_Escape || held === Qt.AltModifier && event.key === Qt.Key_Left)
            return goBack(Qt.TabFocusReason)
        return run(actionOf(event))
    }
    // These are the contacts' here, not the messages'.
    Keys.onShortcutOverride: (event) => event.accepted = actionOf(event) !== ""
    Keys.onPressed: (event) => {
        if (pressKey(event))
            event.accepted = true
    }
}
