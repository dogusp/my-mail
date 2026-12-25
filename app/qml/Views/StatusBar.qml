import QtQuick
import MyMail

// The status bar (DESIGN §3.1): the sync dot and what it means, the folder's counts, and on the
// right the way back from a search, on the window's own surface (its lower corners are round, so nothing is filled here).
// No spinner ever. The core decides the state, the words and what is said aloud.
Item {
    id: bar

    required property var status
    required property var signIn

    signal signInRequested()
    signal outboxRequested()
    signal ageRequested()
    signal importRequested()

    readonly property color dotColor: {
        switch (status.state) {
        case "synced": return Theme.positive
        case "offline":
        case "keyring":
        case "slow": return Theme.warning
        case "needs-sign-in":
        case "problem": return Theme.negative
        default: return Theme.accent
        }
    }

    implicitHeight: Theme.statusBarHeight

    Rectangle {
        objectName: "statusLine"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        height: Theme.borderWidth
        color: Theme.border
    }

    Item {
        anchors.fill: parent
        anchors.topMargin: Theme.borderWidth
        anchors.leftMargin: Theme.space12
        anchors.rightMargin: Theme.space12

        Rectangle {
            id: dot

            objectName: "statusDot"
            visible: bar.status.text.length > 0
            anchors.verticalCenter: parent.verticalCenter
            width: Theme.statusDot
            height: Theme.statusDot
            radius: width / 2
            color: bar.dotColor
        }

        Label {
            id: stateText

            objectName: "statusText"
            anchors.left: dot.right
            anchors.leftMargin: Theme.space6
            anchors.verticalCenter: parent.verticalCenter
            // What the state says comes first; the counts and the hint give way to it.
            width: Math.min(implicitWidth, parent.width - x
                            - (signInLink.visible ? signInLink.width + Theme.space12 : 0))
            textStyle: Label.Sm
            tone: Label.Muted
            text: bar.status.text
            elide: Text.ElideRight
        }

        LinkButton {
            id: signInLink

            objectName: "statusSignIn"
            anchors.left: stateText.right
            anchors.leftMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            visible: bar.status.signInAccount.length > 0
            small: true
            text: AddAccount.signInWord(bar.status.signInAccount) === "Enter password" ? "Enter password" : "Sign in"
            onClicked: {
                bar.signIn.signInAgain(bar.status.signInAccount)
                bar.signInRequested()
            }
        }

        Label {
            id: waitingText

            objectName: "statusWaiting"
            readonly property Item before: signInLink.visible ? signInLink : stateText
            visible: text.length > 0
            x: before.x + before.width + Theme.space16
            width: Math.max(0, Math.min(implicitWidth, parent.width - x))
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: bar.status.waitingText
            elide: Text.ElideRight
        }

        LinkButton {
            id: outboxLink

            objectName: "statusOutbox"
            readonly property Item before: waitingText.visible ? waitingText : waitingText.before
            visible: bar.status.outboxText.length > 0
            x: before.x + before.width + Theme.space16
            anchors.verticalCenter: parent.verticalCenter
            small: true
            text: bar.status.outboxText
            onClicked: bar.outboxRequested()
        }

        LinkButton {
            id: importLink

            objectName: "statusImport"
            readonly property Item before: outboxLink.visible ? outboxLink : outboxLink.before
            visible: bar.status.importText.length > 0
            x: before.x + before.width + Theme.space16
            anchors.verticalCenter: parent.verticalCenter
            small: true
            text: bar.status.importText
            onClicked: bar.importRequested()
        }

        LinkButton {
            id: ageLink

            objectName: "statusAge"
            readonly property Item before: importLink.visible ? importLink : importLink.before
            visible: bar.status.ageText.length > 0
            x: before.x + before.width + Theme.space16
            anchors.verticalCenter: parent.verticalCenter
            small: true
            text: bar.status.ageText
            onClicked: {
                bar.status.ageSeen()
                bar.ageRequested()
            }
        }

        Label {
            id: folderText

            objectName: "statusFolder"
            readonly property Item before: ageLink.visible ? ageLink : ageLink.before
            x: before.x + before.width + Theme.space16
            width: Math.max(0, Math.min(implicitWidth, parent.width - x))
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Sm
            tone: Label.Muted
            text: bar.status.folderText
            elide: Text.ElideRight
        }

        Label {
            objectName: "statusHint"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            // The first to go when there is no room for it.
            visible: text.length > 0
                     && folderText.x + folderText.implicitWidth + Theme.space16 + implicitWidth <= parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: bar.status.hint
        }
    }

    Connections {
        target: bar.status

        function onAnnouncement(text: string) {
            bar.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.StatusBar
    Accessible.name: [status.text, status.waitingText, status.outboxText, status.importText, status.ageText, status.folderText].filter(text => text.length > 0).join(". ")
}
