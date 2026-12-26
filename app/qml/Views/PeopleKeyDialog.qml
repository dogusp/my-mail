pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What is asked about somebody else's key (DESIGN §3.41): "Is this Mateo's key?", its groups alone, and "Trust Example Ltd's
// certificate?". Which one is open is the core's (`PeopleKeys.step`, ARCHITECTURE §9.18). Esc is "Later": it decides nothing.
Dialog {
    id: dialog

    required property var people

    readonly property string step: people.step
    readonly property bool trusting: step === "trust"

    function focusStep() {
        const item = steps.item as KeyStep
        if (!item || !visible)
            return
        item.firstHold?.rest()
        item.firstItem.forceActiveFocus(keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason)
    }

    // The step that was opened last, by its number. A new one can come while the last fades away, of the same kind too: the end of that
    // fade must not close it.
    property int seen: 0

    function follow() {
        seen = people.turn
        if (step.length === 0) {
            close()
            return
        }
        const holder = parent?.Window.activeFocusItem ?? null
        const keyboard = holder !== null && holder.visualFocus === true
        // One that comes while the last fades away opens it again.
        if (visible && !keeper.leaving) {
            keyboardFocus = keyboardFocus || keyboard
            contentItem.Accessible.announce(people.title)
            Qt.callLater(focusStep)
        } else if (keyboard) {
            openFromKeyboard()
        } else {
            openFromPointer()
        }
    }

    title: people.title
    header: null
    preferredWidth: trusting ? Theme.confirmWidth : Theme.keyDialogWidth
    preferredHeight: Math.max(Theme.keyDialogHeight, Theme.scaled(Theme.keyDialogHeight))
    padding: Theme.space24
    bottomPadding: Theme.space22
    initialFocusItem: (steps.item as KeyStep)?.firstItem ?? null
    initialHold: (steps.item as KeyStep)?.firstHold ?? null

    onStepChanged: Qt.callLater(follow)
    Component.onCompleted: if (step.length > 0) Qt.callLater(follow)
    onClosed: if (step.length > 0 && people.turn === seen) people.closeStep()

    Connections {
        target: dialog.people

        // The next company of the same file, too: the safe answer has the keyboard again.
        function onTurnChanged() {
            Qt.callLater(dialog.follow)
        }
    }

    contentItem: Item {
        implicitWidth: dialog.preferredWidth - 2 * Theme.space24
        implicitHeight: Theme.keyDialogHeight - Theme.space24 - Theme.space22

        Loader {
            id: steps

            anchors.fill: parent
            focus: true
            sourceComponent: dialog.step === "compare" ? compare
                           : dialog.step === "show" ? show
                           : dialog.step === "trust" ? trust : null
        }

        Connections {
            target: dialog.people

            function onProblemChanged() {
                if (dialog.people.problem.length > 0)
                    steps.Accessible.announce(dialog.people.problem)
            }
        }
    }

    component Words: Label {
        width: parent ? parent.width : implicitWidth
        visible: text.length > 0
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
    }

    component Note: Label {
        width: parent ? parent.width : implicitWidth
        visible: text.length > 0
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Sm
        tone: Label.Muted
        wrapMode: Text.Wrap
    }

    component Digits: KeyGroups {
        width: parent ? parent.width : implicitWidth
        groups: dialog.people.groups
        spoken: dialog.people.spoken
    }

    Component {
        id: compare

        KeyStep {
            keys: dialog.people
            firstItem: match
            firstHold: match.hold

            Words {
                objectName: "keyMessage"
                text: dialog.people.message
            }
            Digits {}
            Note {
                objectName: "keyGroupsNote"
                text: dialog.people.groupsNote
            }
            Words {
                objectName: "keyNotice"
                text: dialog.people.notice
            }
            KeyWait {
                keys: dialog.people
            }

            buttons: [
                Button {
                    id: match

                    objectName: "keyMatch"
                    variant: Button.Primary
                    enabled: !dialog.people.busy
                    text: "They match"
                    onClicked: dialog.people.say(true)
                },
                Button {
                    objectName: "keyDiffer"
                    enabled: !dialog.people.busy
                    text: "They don't"
                    onClicked: dialog.people.say(false)
                },
                TextButton {
                    objectName: "keyLater"
                    implicitHeight: Theme.controlLg
                    text: "Later"
                    onClicked: dialog.close()
                }
            ]
        }
    }

    Component {
        id: show

        KeyStep {
            keys: dialog.people
            firstItem: closeButton

            Words {
                objectName: "keyMessage"
                text: dialog.people.message
            }
            Digits {}
            Note {
                text: dialog.people.groupsNote
            }

            buttons: Button {
                id: closeButton

                objectName: "keyClose"
                text: "Close"
                onClicked: dialog.close()
            }
        }
    }

    Component {
        id: trust

        KeyStep {
            keys: dialog.people
            firstItem: refuse
            firstHold: refuse.hold

            Words {
                objectName: "keyMessage"
                text: dialog.people.message
            }
            Digits {}
            Note {
                text: dialog.people.groupsNote
            }
            KeyWait {
                keys: dialog.people
            }

            buttons: [
                Button {
                    id: refuse

                    objectName: "keyDistrust"
                    variant: Button.Primary
                    text: "Don't trust it"
                    // Not the dialog's own closing: another company of the same file may follow.
                    onClicked: dialog.people.closeStep()
                },
                Button {
                    objectName: "keyTrust"
                    enabled: !dialog.people.busy
                    text: "Trust it"
                    onClicked: dialog.people.trust()
                }
            ]
        }
    }
}
