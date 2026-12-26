pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What encrypting can't do, in plain words (DESIGN §3.41): before the first key is made, and where a mail is written.
Column {
    id: list

    readonly property var limits: [
        ["info", "Hide who wrote to whom, when, and how much. Mail servers need that."],
        ["send", "Hide blind copies from your own mail server. The copy in your Sent folder can name them too."],
        ["mail", "Hide the subject in every program. With a key it is hidden, with a certificate it isn't."],
        ["people", "Protect what the others do with it. They can pass it on."],
        ["key", "Help when a key is lost. Without its backup, encrypted mail stays closed, for my-mail too."],
        ["search", "Be found by its text, unless you allow that here."],
        ["phone", "Be read on your phone or in the browser, unless your key is there as well."],
        ["save", "What you wrote before you switched Encrypt on may stay on this computer's disk for a while, though my-mail deletes it."],
        ["calendar", "Mails about meetings, such as invitations and answers, can't be encrypted."]
    ]

    spacing: Theme.space12

    Repeater {
        model: list.limits

        Item {
            id: limit

            required property var modelData

            width: parent ? parent.width : 0
            implicitHeight: words.implicitHeight

            Icon {
                y: Math.round((Theme.textBaseLine - height) / 2)
                glyph: limit.modelData[0]
                color: Theme.muted
            }

            Label {
                id: words

                objectName: "keyLimit"
                x: Theme.icon + Theme.space10
                width: parent.width - x
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: limit.modelData[1]
            }
        }
    }
}
