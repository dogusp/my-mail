pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Writing, "Spelling" (DESIGN §3.9): whether what is written is checked, and in which
// languages. `Spelling` (ARCHITECTURE §9.7) says what there is; without a dictionary the row says so and
// where one comes from.
Column {
    id: part

    Component.onCompleted: Spelling.lookAgain()

    SettingsHeading {
        width: part.width
        text: "Spelling"
        note: "Words that my-mail doesn't know get a line under them while you write. Right-click one for suggestions. Nothing you write leaves this computer for it."
    }

    SettingRow {
        width: part.width
        settingId: "spelling"
        name: "Check spelling"

        Switch {
            objectName: "checkSpelling"
            text: "Check spelling"
            on: Spelling.on
            onToggleRequested: (on) => Spelling.setOn(on)
        }
    }

    SettingRow {
        width: part.width
        settingId: "spelling-languages"
        name: "Languages"
        note: Spelling.note
        warning: Spelling.warning
        last: true

        SelectButton {
            id: button

            objectName: "spellingLanguages"
            small: true
            implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
            enabled: Spelling.canChoose[0] ?? false
            text: Spelling.chosenText
            spokenName: "Languages: " + text
            open: menu.visible
            onClicked: visualFocus ? menu.openFromKeyboard() : menu.open()

            Menu {
                id: menu

                objectName: "spellingLanguagesMenu"
                name: "Languages"
                y: button.height + Theme.space4
                x: Math.min(0, button.width - width)
                width: Math.max(button.width, implicitWidth)

                Repeater {
                    model: Spelling.languages

                    delegate: MenuItem {
                        required property int index
                        required property string modelData

                        text: modelData
                        markable: true
                        marked: Spelling.marked[index] ?? false
                        enabled: Spelling.canChoose[index] ?? false
                        onTriggered: Spelling.choose(index)
                    }
                }
            }
        }
    }
}
