pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Import and export (DESIGN §3.43): mail, calendars and contacts from files and into files, and what runs or was done before. The core has all of it (`MailFiles`,
// ARCHITECTURE §9.16); the steps are in a dialog of the window (`FilesDialog`).
SettingsPage {
    id: page

    required property var files
    // The core's object behind `SaveFilesDialog` (`MailSaving`).
    required property var saving

    // The palette's "bring in mail" and "save mail, calendars and contacts as files" lead to their boxes.
    function reveal(settingId: string): bool {
        const [found, button] = settingId === "bring-in" ? [box, choose] : settingId === "save-mail" ? [saveBox, save] : [null, null]
        if (!found)
            return false
        bringIntoSight(found)
        button.forceActiveFocus(Qt.TabFocusReason)
        return true
    }

    title: "Import and export"
    Component.onCompleted: page.files.refresh()

    FilesBox {
        id: box

        objectName: "bringIn"
        width: parent.width
        glyph: "folder"
        title: "Bring in mail, calendars and contacts"
        note: "From Outlook (.pst), Thunderbird and others (.mbox), single messages (.eml), calendars (.ics) and contacts (.vcf). A folder can be Thunderbird's profile, an unpacked Google Takeout, or one from Apple Mail."

        Button {
            id: choose

            objectName: "chooseFiles"
            size: Button.Small
            text: "Choose files…"
            Accessible.description: box.title
            onClicked: page.files.act("files")
        }
        Button {
            objectName: "chooseFolder"
            size: Button.Small
            text: "Choose a folder…"
            Accessible.description: box.title
            onClicked: page.files.act("folder")
        }
    }

    FilesBox {
        id: saveBox

        objectName: "saveAsFiles"
        width: parent.width
        glyph: "save"
        title: "Save mail, calendars and contacts as files"
        note: "A copy that other programs can read. Everything stays where it is."

        Button {
            id: save

            objectName: "saveFiles"
            size: Button.Small
            text: "Save…"
            Accessible.description: saveBox.title
            onClicked: page.saving.act("save")
        }
    }

    SettingsHeading {
        objectName: "filesHeading"
        visible: rows.count > 0
        text: "Now and before"
    }

    Column {
        width: parent.width

        Repeater {
            id: rows

            model: MailFilesList {
                show: "rows"
            }

            delegate: FilesRow {
                width: parent?.width ?? 0
                last: index === rows.count - 1
                onActed: (id) => page.files.actOn(key, id)
                onFocusLost: Qt.callLater(() => choose.forceActiveFocus(Qt.OtherFocusReason))
            }
        }
    }
}
