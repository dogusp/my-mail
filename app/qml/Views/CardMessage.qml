import QtQuick
import MyMail

// The words of a message that is sent on (DESIGN §3.3): 13/1.5 `textSoft`, selectable so they can be copied by hand.
TextEdit {
    property bool mono: false

    readOnly: true
    selectByMouse: true
    textFormat: Text.PlainText
    wrapMode: TextEdit.Wrap
    font.family: mono ? Theme.monoFontFamily : Theme.fontFamily
    font.pixelSize: Theme.note
    color: Theme.textSoft
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn
    activeFocusOnPress: false
    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
