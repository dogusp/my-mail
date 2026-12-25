import QtQuick
import QtQuick.Templates as T
import MyMail

// The small panel for a new event (DESIGN §3.29, "Quick"): a title is enough. The day and the time are read from what is typed and
// said in words before saving; the event stands in the grid meanwhile. All of it is the core's (`quick`). Enter saves, Esc throws it
// away.
PickerPopup {
    id: panel

    required property var quick

    // It was saved, or goes on in the form: closing it throws nothing away.
    property bool settled: false

    function showBeside(place: Item, view: var) {
        settled = false
        titleField.text = quick.title
        openedFromKeyboard = view.visualFocus
        returnFocusTo = view
        parent = T.Overlay.overlay
        const at = place.mapToItem(parent, 0, 0)
        const right = at.x + place.width + Theme.space8
        const left = at.x - width - Theme.space8
        x = Math.round(right + width + margins <= parent.width ? right
            : left >= margins ? left : Math.max(margins, Math.min(parent.width - width - margins, at.x)))
        const beside = right + width + margins <= parent.width || left >= margins
        const top = beside ? at.y : at.y + place.height + Theme.space6
        y = Qt.binding(() => Math.round(Math.max(margins, Math.min((parent?.height ?? 0) - height - margins, top))))
        open()
        titleField.cursorPosition = titleField.length
    }

    objectName: "calendarQuick"
    name: "New event"
    width: Math.min(Theme.scaled(Theme.quickEventWidth), (parent?.width ?? Theme.quickEventWidth) - 2 * margins)
    leftPadding: Theme.space16
    rightPadding: Theme.space16
    topPadding: Theme.space14
    bottomPadding: Theme.space14
    initialFocusItem: titleField

    onAboutToHide: {
        if (!settled)
            quick.close()
    }

    Connections {
        target: panel.quick

        function onFinished() {
            panel.settled = true
            panel.close()
        }
    }

    contentItem: Column {
        spacing: Theme.space10

        T.TextField {
            id: titleField

            objectName: "quickTitle"
            width: parent.width
            implicitHeight: Theme.scaled(Theme.quickTitleHeight)
            leftPadding: Theme.space12
            rightPadding: Theme.space12
            verticalAlignment: TextInput.AlignVCenter
            selectByMouse: true
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textLg
            font.weight: length > 0 ? Theme.weightMedium : Theme.weightRegular
            color: Theme.text
            selectionColor: Theme.textMarked
            selectedTextColor: Theme.textMarkedOn
            onTextEdited: panel.quick.setTitle(text)
            onAccepted: panel.quick.save()

            background: Rectangle {
                radius: Theme.radiusControl
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                FocusRing {
                    shown: titleField.activeFocus
                }
            }
            Label {
                visible: titleField.length === 0 && titleField.preeditText.length === 0
                x: titleField.leftPadding
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Lg
                weight: Theme.weightRegular
                tone: Label.Muted
                text: "Add a title"
                Accessible.ignored: true
            }
            FieldMenu {
                target: titleField
                spelling: true
            }

            Accessible.role: Accessible.EditableText
            Accessible.name: "Title"
        }

        Item {
            width: parent.width
            implicitHeight: when.height

            Icon {
                id: clock

                x: Theme.space6
                y: Math.round((Theme.textBaseLine - height) / 2)
                glyph: "clock"
            }
            Label {
                id: when

                objectName: "quickWhen"
                x: clock.x + clock.width + Theme.space8
                width: parent.width - x
                textStyle: Label.Base
                tone: Label.Soft
                text: panel.quick.whenText
                wrapMode: Text.Wrap
                // It follows what is typed.
                onTextChanged: if (panel.opened) Accessible.announce(when.text)
            }
        }
        Item {
            width: parent.width
            implicitHeight: calendars.height

            Icon {
                x: Theme.space6
                anchors.verticalCenter: parent.verticalCenter
                glyph: "calendar"
            }
            CalendarChoice {
                id: calendars

                objectName: "quickCalendar"
                x: clock.x + clock.width
                width: Math.min(implicitWidth, parent.width - x)
                source: panel.quick
            }
        }
        Label {
            objectName: "quickRead"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: panel.quick.readText
            wrapMode: Text.Wrap
        }

        Item {
            width: parent.width
            implicitHeight: save.height

            Button {
                id: save

                objectName: "quickSave"
                size: Button.Small
                variant: Button.Primary
                text: "Save"
                shortcut: "Enter"
                enabled: panel.quick.canSave
                onClicked: panel.quick.save()
            }
            Button {
                objectName: "quickMore"
                visible: panel.quick.hasForm
                anchors.left: save.right
                anchors.leftMargin: Theme.space8
                size: Button.Small
                text: "More options"
                shortcut: Session.placeKey("calendar", "new-meeting")
                onClicked: panel.quick.moreOptions()
            }
            Kbd {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                keys: "Enter"
            }
        }

        Keys.onPressed: (event) => {
            if (panel.quick.hasForm && Session.placeAction("calendar", event.key, event.modifiers) === "new-meeting") {
                panel.quick.moreOptions()
                event.accepted = true
            }
        }
    }
}
