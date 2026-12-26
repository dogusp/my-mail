pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The key is here (DESIGN §3.41): where its backup is, what a file left out, and how others come by the public key.
KeyStep {
    id: step

    firstItem: done

    // A check box whose line of explanation stands under it.
    component Choice: Column {
        id: choice

        property alias text: box.text
        property alias value: box.value
        property string note

        signal toggleRequested()

        width: parent ? parent.width : implicitWidth

        CheckBox {
            id: box

            objectName: choice.objectName + "Box"
            width: parent.width
            showText: true
            targetSize: Theme.checkBoxSize + Theme.space12
            onToggleRequested: choice.toggleRequested()
            Accessible.description: choice.note
        }

        Label {
            x: Theme.checkBoxSize + Theme.space12
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Note
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: choice.note
            Accessible.ignored: true
        }
    }

    Item {
        visible: step.keys.fileName.length > 0
        width: parent.width
        implicitHeight: saved.implicitHeight

        Icon {
            y: Math.round((Theme.textBaseLine - height) / 2)
            glyph: "check"
            color: Theme.positive
        }

        Label {
            id: saved

            objectName: "keySaved"
            x: Theme.icon + Theme.space10
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            tone: Label.Soft
            wrapMode: Text.Wrap
            text: step.keys.fileName
        }
    }

    Repeater {
        model: step.keys.lines

        BoxedNote {
            required property var modelData

            objectName: "keyLeftOut"
            width: parent ? parent.width : 0
            title: modelData.name
            text: modelData.text
            Component.onCompleted: Accessible.announce(Accessible.name)
        }
    }

    Label {
        objectName: "keyMessage"
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    Choice {
        objectName: "keyAlong"
        visible: step.keys.canPublish
        text: "Send it along with my messages"
        note: "Unseen, in every signed or encrypted message from this account."
        value: step.keys.sendAlong ? CheckMark.On : CheckMark.Off
        onToggleRequested: step.keys.setGoesAlong(!step.keys.sendAlong)
    }

    Choice {
        id: list

        // Only what "Done" does: nothing leaves this computer before.
        property bool chosen: false

        objectName: "keyList"
        visible: step.keys.canPublish
        text: "Put it on the public list"
        note: "keys.openpgp.org: anybody who knows your address can find it. They ask you by mail first."
        value: chosen ? CheckMark.On : CheckMark.Off
        onToggleRequested: chosen = !chosen
    }

    buttons: Button {
        id: done

        objectName: "keyDone"
        variant: Button.Primary
        text: "Done"
        onClicked: step.keys.finish(list.chosen && step.keys.canPublish)
    }
}
