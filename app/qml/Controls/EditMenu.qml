pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The menu of a text (DESIGN §3.2): Cut, Copy, Paste and Select all, over them what was meant by a word
// that is misspelt, and what to do about that word. It decides nothing: the text says what can be done
// and does it.
//
// Looking for suggestions takes a moment, so the menu opens when they are there: its rows never move
// under the pointer.
Menu {
    id: root

    name: "Edit"

    property bool selected: false
    property bool editable: true
    property bool pasteable: false
    property bool pasteableWords: false
    property bool everything: false
    // A formatted text can also take the clipboard's words alone.
    property bool formatted: false
    // The word it is about: misspelt, or right because the user added it.
    property string word
    property bool wrong: false
    property bool added: false
    property list<string> suggestions: []
    // From the moment the menu takes the keyboard until the text has it back.
    property bool taken: false

    signal cutRequested()
    signal copyRequested()
    signal pasteRequested(bool plain)
    signal selectAllRequested()
    signal replaceRequested(string by)

    property int ticket: 0
    property bool byKeyboard: false

    // Opens at a place of `parent`; `about` is the word there and `paragraph` what it stands in.
    function openAt(place: point, keyboard: bool, about: string, misspelt: bool, paragraph: string) {
        x = place.x
        y = place.y
        byKeyboard = keyboard
        word = about
        wrong = misspelt
        added = !misspelt && about.length > 0 && Spelling.isAdded(about)
        suggestions = []
        ticket = misspelt ? Spelling.suggest(about, paragraph) : 0
        if (ticket > 0)
            patience.restart()
        else
            show()
    }

    function show() {
        patience.stop()
        ticket = 0
        taken = true
        lead()
        if (byKeyboard)
            openFromKeyboard()
        else
            open()
    }

    // From here on the keys are the text's again; what is typed as the menu fades counts.
    onAboutToHide: taken = false

    readonly property Connections answers: Connections {
        target: Spelling

        function onSuggested(ticket: int, words: list<string>) {
            if (ticket !== root.ticket)
                return
            // (Qt 6.12 makes [""] of an empty list a function returns.)
            root.suggestions = Array.from(words)
            root.show()
        }
    }

    readonly property Timer patience: Timer {
        interval: Theme.tooltipDelay
        onTriggered: root.show()
    }

    // The rows about the word stand before the others, and are made anew each time. (A `Repeater` puts
    // rows that come later in the wrong places.)
    function lead() {
        while (leading > 0) {
            removeItem(itemAt(0))
            leading -= 1
        }
        suggestions.forEach((by, index) => put(entry, {
            objectName: "suggestion" + index, text: by, strong: true, run: () => replaceRequested(by)
        }))
        if (suggestions.length > 0)
            put(line, {})
        if (wrong) {
            put(entry, { objectName: "addWord", text: "Add to dictionary", run: () => Spelling.add(word) })
            put(entry, { objectName: "ignoreWord", text: "Ignore", run: () => Spelling.ignore(word) })
        } else if (added) {
            put(entry, { objectName: "removeWord", text: "Remove from dictionary", run: () => Spelling.remove(word) })
        }
        if (wrong || added)
            put(line, {})
    }

    property int leading: 0

    function put(kind: Component, properties: var) {
        insertItem(leading, kind.createObject(contentItem, properties) as Item)
        leading += 1
    }

    readonly property Component entry: Component {
        MenuItem {
            id: item

            property bool strong: false
            property var run

            font.weight: strong ? Theme.weightSemiBold : Theme.weightRegular
            onTriggered: item.run()
        }
    }
    readonly property Component line: Component {
        MenuSeparator {}
    }

    MenuItem {
        objectName: "cutText"
        text: "Cut"
        shortcut: "Ctrl+X"
        enabled: root.selected && root.editable
        onTriggered: root.cutRequested()
    }
    MenuItem {
        objectName: "copyText"
        text: "Copy"
        shortcut: "Ctrl+C"
        enabled: root.selected
        onTriggered: root.copyRequested()
    }
    MenuItem {
        objectName: "pasteText"
        text: "Paste"
        shortcut: "Ctrl+V"
        enabled: root.pasteable && root.editable
        onTriggered: root.pasteRequested(false)
    }
    Repeater {
        model: root.formatted ? 1 : 0

        delegate: MenuItem {
            objectName: "pasteWords"
            text: "Paste without formatting"
            shortcut: "Ctrl+Shift+V"
            enabled: root.pasteableWords && root.editable
            onTriggered: root.pasteRequested(true)
        }
    }
    MenuSeparator {}
    MenuItem {
        objectName: "selectAllText"
        text: "Select all"
        shortcut: "Ctrl+A"
        enabled: !root.everything
        onTriggered: root.selectAllRequested()
    }
}
