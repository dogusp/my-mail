pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A button that shows what is chosen and opens the choices in a menu (DESIGN §3.2, §3.9). It decides
// nothing: `chosen` says which one was picked, and whoever owns the state changes `currentIndex`.
SelectButton {
    id: control

    // What it is for, said before the value ("New messages from Work").
    required property string name
    required property list<string> choices
    property int currentIndex: -1
    // A line under each choice that says what it means; the rows are taller then.
    property list<string> notes: []
    // The menu's left edge is the button's: it stands on its own, not at a page's edge.
    property bool menuLeft: false
    property int menuWidth: Theme.menuWidth

    signal chosen(int index)

    // Its menu with the keyboard on the first line, for a list whose rows have the keys.
    function openMenu() {
        menu.openFromKeyboard()
    }

    text: choices[currentIndex] ?? ""
    spokenName: name + ": " + text
    onClicked: visualFocus ? menu.openFromKeyboard() : menu.open()
    open: menu.visible

    Menu {
        id: menu

        objectName: "dropDownMenu"
        name: control.name
        y: control.height + Theme.space4
        // Right edges aligned when it is the wider one: the button is at the page's edge.
        x: control.menuLeft ? 0 : Math.min(0, control.width - width)
        width: control.menuWidth

        Repeater {
            model: control.choices

            delegate: MenuItem {
                id: item

                required property int index
                required property string modelData

                text: modelData
                markable: true
                marked: index === control.currentIndex
                onTriggered: control.chosen(index)

                readonly property string detail: control.notes[index] ?? ""
                Accessible.description: detail

                Binding {
                    when: item.detail.length > 0
                    item.contentItem: detailed
                }

                Item {
                    id: detailed

                    visible: item.detail.length > 0
                    implicitHeight: Math.max(Theme.menuRowTall, lines.implicitHeight + Theme.space6)

                    Icon {
                        anchors.verticalCenter: parent.verticalCenter
                        glyph: item.marked ? "check" : ""
                        color: item.labelColor
                    }

                    Column {
                        id: lines

                        anchors.left: parent.left
                        anchors.leftMargin: Theme.icon + Theme.space8
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter

                        Label {
                            width: parent.width
                            textStyle: Label.Base
                            elide: Text.ElideRight
                            text: item.text
                            Accessible.ignored: true
                        }
                        Label {
                            width: parent.width
                            textStyle: Label.Sm
                            tone: Label.Muted
                            elide: Text.ElideRight
                            text: item.detail
                            Accessible.ignored: true
                        }
                    }
                }
            }
        }
    }
}
