import QtQuick
import QtQuick.Templates as T
import MyMail

// What a popup is called by a screen reader. `Accessible` can only be attached to an item, and a popup
// is none: its own item, the one that holds the content, says it.
QtObject {
    id: spoken

    required property T.Popup popup
    required property string name
    readonly property Item item: popup.contentItem ? popup.contentItem.parent : null

    function say() {
        if (item)
            item.Accessible.name = name
    }

    onNameChanged: say()
    onItemChanged: say()
    Component.onCompleted: say()
}
