import QtQuick
import MyMail

// A setting of an event that is chosen from a menu (DESIGN §3.29): what holds, and a chevron. The core gives the lines.
SelectButton {
    id: choice

    required property string name
    // `[{ text, chosen }]`, with `group` where a line is drawn between.
    required property var choices
    property int menuWidth: Theme.menuWidth

    signal picked(int index)

    readonly property alias menu: choiceMenu

    small: true
    spokenName: name + ": " + text
    open: choiceMenu.visible
    onClicked: choiceMenu.show(choices.map((one, index) => ({
        command: String(index), text: one.text, keys: "", destructive: false, group: one.group ?? "", marked: one.chosen
    })), choice, null, visualFocus, false)

    ActionsMenu {
        id: choiceMenu

        name: choice.name
        leastWidth: choice.menuWidth
        onChosen: (index) => choice.picked(Number(index))
    }
}
