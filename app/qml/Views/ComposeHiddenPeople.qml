pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Who is in the Bcc of the messages that are attached (DESIGN §3.2): under each file's heading its people, one below the other. It is only
// read: the arrows scroll a long list, `Esc` closes it.
PickerPopup {
    id: panel

    // `[{ title, people: [{ name, address }] }]`
    required property var files

    readonly property string said: files.map(file => file.title + ": " + file.people.map(one => [one.name, one.address]
                                   .filter(part => part.length > 0).join(", ")).join("; ")).join(". ")

    objectName: "hiddenPeople"
    name: files.length === 1 ? files[0].title : "In Bcc"
    width: Math.min(Theme.scaled(Theme.audienceMenuWidth), (parent?.Window.width ?? Theme.audienceMenuWidth) - 2 * margins)
    topPadding: Theme.space14
    bottomPadding: Theme.space14
    leftPadding: Theme.space16
    rightPadding: Theme.space16
    initialFocusItem: whole

    contentItem: FocusScope {
        id: whole

        implicitHeight: Math.min(column.height, Theme.scaled(Theme.audienceMenuWidth))

        function scroll(by: real) {
            page.contentY = Math.max(0, Math.min(page.contentHeight - page.height, page.contentY + by))
        }
        Keys.onUpPressed: scroll(-Theme.controlXl)
        Keys.onDownPressed: scroll(Theme.controlXl)
        Keys.onPressed: (event) => {
            const step = event.key === Qt.Key_PageUp ? -page.height
                       : event.key === Qt.Key_PageDown ? page.height
                       : event.key === Qt.Key_Home ? -page.contentHeight
                       : event.key === Qt.Key_End ? page.contentHeight : 0
            if (step !== 0) {
                scroll(step)
                event.accepted = true
            }
        }

        // It is read as one.
        activeFocusOnTab: false
        Accessible.role: Accessible.Dialog
        Accessible.name: panel.name
        Accessible.description: panel.said
        Accessible.focusable: true

        ScrollPage {
            id: page

            anchors.fill: parent
            followed: column
            contentHeight: column.height

            Column {
                id: column

                width: parent.width
                spacing: Theme.space14

                Repeater {
                    model: panel.files

                    Column {
                        id: file

                        required property var modelData

                        width: column.width
                        spacing: Theme.space6

                        AnyScriptLabel {
                            objectName: "hiddenTitle"
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            weight: Theme.weightSemiBold
                            wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                            text: file.modelData.title
                            Accessible.role: Accessible.Heading
                        }

                        Repeater {
                            model: file.modelData.people

                            Column {
                                id: person

                                required property var modelData

                                width: file.width

                                AnyScriptLabel {
                                    objectName: "hiddenName"
                                    width: parent.width
                                    horizontalAlignment: Text.AlignLeft
                                    textStyle: Label.Md
                                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                    text: person.modelData.name
                                }
                                AnyScriptLabel {
                                    objectName: "hiddenAddress"
                                    visible: text.length > 0
                                    width: parent.width
                                    horizontalAlignment: Text.AlignLeft
                                    textStyle: Label.Sm
                                    tone: Label.Muted
                                    wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                                    text: person.modelData.address
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
