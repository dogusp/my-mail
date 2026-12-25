pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Rules in Outlook may be lost" (DESIGN §3.42): asked once for each account before the first change to its rules
// at Microsoft, and shown to be read again from "Read more" (`asks` off).
Dialog {
    id: dialog

    property bool asks: true

    // It was asked, and this is the answer; it comes once.
    signal answered(bool change)

    property bool settled: false

    function finish(change: bool, fromKeyboard: bool) {
        closedFromKeyboard = fromKeyboard
        settled = true
        close()
        answered(change)
    }

    title: "Rules in Outlook may be lost"
    preferredWidth: Theme.rulesWarningWidth
    header: null
    initialFocusItem: cancel
    onAboutToShow: settled = false
    // Esc: nothing is changed.
    onClosed: if (!settled) answered(false)

    component Point: Item {
        id: point

        required property string text

        implicitHeight: words.height

        Rectangle {
            x: Theme.space6
            y: Math.round((Theme.textMdLine - height) / 2)
            width: Theme.space4
            height: width
            radius: width / 2
            color: Theme.muted
        }

        Label {
            id: words

            x: Theme.space18
            width: parent.width - x
            textStyle: Label.Paragraph
            wrapMode: Text.Wrap
            text: point.text
        }
    }

    contentItem: Flickable {
        implicitHeight: column.implicitHeight
        contentWidth: width
        contentHeight: column.implicitHeight
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: interactive

        Column {
            id: column

            readonly property real room: width - leftPadding - rightPadding

            width: parent.width
            topPadding: Theme.space20
            leftPadding: Theme.space24
            rightPadding: Theme.space24
            bottomPadding: Theme.space24
            spacing: Theme.space10

            Label {
                objectName: "warningTitle"
                width: column.room
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.title
                Accessible.role: Accessible.Heading
            }

            Label {
                width: column.room
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "Microsoft warns that changing rules outside Outlook can delete two kinds of rules. my-mail isn't shown them, so it can't keep them for you:"
            }

            Point {
                width: column.room
                text: "rules you switched off in Outlook on a computer"
            }

            Point {
                width: column.room
                text: "rules for mail you send"
            }

            Label {
                width: column.room
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "Never made rules in Outlook on a computer? Then this doesn't concern you."
            }

            NoticeBar {
                width: column.room
                iconName: "info"
                iconColor: Theme.muted
                message: "To keep them, save them in classic Outlook first: File, Manage Rules & Alerts, Options, Export Rules. The new Outlook can't save rules."
            }

            Flow {
                width: column.room
                topPadding: Theme.space8
                spacing: Theme.space8
                layoutDirection: Qt.RightToLeft

                Button {
                    id: act

                    objectName: "warningChange"
                    visible: dialog.asks
                    text: "Change rules"
                    KeyNavigation.left: cancel
                    KeyNavigation.tab: cancel
                    KeyNavigation.backtab: cancel
                    onClicked: dialog.finish(true, visualFocus)
                }

                Button {
                    id: cancel

                    objectName: "warningCancel"
                    text: dialog.asks ? "Cancel" : "Close"
                    KeyNavigation.right: act.visible ? act : null
                    KeyNavigation.tab: act.visible ? act : null
                    KeyNavigation.backtab: act.visible ? act : null
                    onClicked: dialog.finish(false, visualFocus)
                }
            }
        }
    }
}
