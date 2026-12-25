pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Where an event is (DESIGN §3.29): typed, with the rooms and places used before under it. Which ones match is the core's
// (`form.places`). Down goes into them, Enter takes the marked one, Esc closes them.
T.TextField {
    id: field

    required property var form
    property int marked: -1

    function take(row: int) {
        const place = form.places[row]
        if (place === undefined)
            return
        list.close()
        form.setPlace(place)
        text = place
    }

    implicitHeight: Theme.control
    padding: 0
    verticalAlignment: TextInput.AlignVCenter
    selectByMouse: true
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textBase
    color: Theme.text
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn
    background: null
    text: form.place
    onTextEdited: {
        form.setPlace(text)
        marked = -1
        if (form.places.length > 0)
            list.open()
        else
            list.close()
    }
    onActiveFocusChanged: if (!activeFocus) list.close()

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier || readOnly)
            return
        const count = form.places.length
        if (event.key === Qt.Key_Down && count > 0) {
            marked = list.visible ? Math.min(count - 1, marked + 1) : 0
            list.open()
        } else if (event.key === Qt.Key_Up && list.visible) {
            marked = Math.max(0, marked - 1)
        } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && list.visible && marked >= 0) {
            take(marked)
        } else if (event.key === Qt.Key_Escape && list.visible) {
            list.close()
        } else {
            return
        }
        event.accepted = true
    }
    onMarkedChanged: if (list.visible && marked >= 0) Accessible.announce(form.places[marked])

    FieldMenu {
        target: field
    }

    T.Popup {
        id: list

        objectName: "placeList"
        y: field.height + Theme.space6
        width: Math.max(Theme.scaled(Theme.menuWidth), Math.min(field.width, Theme.scaled(Theme.pickerWidth)))
        implicitHeight: implicitContentHeight + topPadding + bottomPadding
        padding: Theme.menuPadding
        margins: Theme.space6
        closePolicy: T.Popup.CloseOnPressOutsideParent
        onClosed: field.marked = -1

        background: FloatingSurface {
            elevation: FloatingSurface.Popup
        }
        contentItem: Column {
            Repeater {
                model: field.form.places

                PickerRow {
                    required property int index
                    required property string modelData

                    objectName: "place" + index
                    width: list.availableWidth
                    iconName: "place"
                    text: modelData
                    marked: index === field.marked
                    onActivated: field.take(index)
                }
            }
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: "Where"
    Accessible.description: list.visible ? form.places.length + " suggestions" : ""
}
