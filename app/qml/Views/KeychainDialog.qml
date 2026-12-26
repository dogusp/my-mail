pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The card before macOS asks for the password (DESIGN §3.46): after an update it wants to know whether the new version may open the
// sign-ins, in a window that says neither why nor which button helps. Any way out but Continue is "Not now". When it comes is the core's to
// say (`notices.warnsOfQuestion`); on other systems it never does.
Dialog {
    id: dialog

    // The core's (ARCHITECTURE §9.13): `warnsOfQuestion`, `actOnKeyring()`, `leaveKeyring()`.
    required property var notices
    // The window it is over is on the screen.
    property bool canShow: true

    readonly property bool wanted: canShow && notices.warnsOfQuestion
    readonly property string step: "Type the password you unlock this Mac with, then choose Always Allow."
    readonly property string choice: "Always Allow."

    function follow() {
        // One that comes while the last fades away opens it again.
        if (wanted && (!visible || keeper.leaving))
            openFromPointer()
        else if (!wanted && visible)
            close()
    }

    title: "macOS will ask for your password"
    preferredWidth: Theme.keychainWidth
    header: null
    initialFocusItem: goOn
    onWantedChanged: follow()
    Component.onCompleted: follow()
    // Esc is an answer too.
    onClosed: notices.leaveKeyring()

    contentItem: Flickable {
        id: page

        // Large text in a low window: it scrolls.
        implicitHeight: column.implicitHeight
        contentWidth: width
        contentHeight: column.implicitHeight
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: true

        Column {
            id: column

            readonly property real room: width - leftPadding - rightPadding

            width: page.width
            topPadding: Theme.space20
            leftPadding: Theme.space24
            rightPadding: Theme.space24
            bottomPadding: Theme.space24
            spacing: Theme.space8

            Label {
                objectName: "keychainTitle"
                width: column.room
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.title
                Accessible.role: Accessible.Heading
            }

            Label {
                objectName: "keychainWhy"
                width: column.room
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "my-mail was updated, so macOS wants to know whether the new one may open your sign-ins. "
                    + "The question comes from macOS, once."
            }

            // Text is never markup here, so the button's name is bold as words of their own.
            Flow {
                objectName: "keychainStep"
                width: column.room
                spacing: Math.ceil(gap.advanceWidth)

                TextMetrics {
                    id: gap

                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.paragraph
                    text: " "
                }
                Repeater {
                    model: dialog.step.split(" ")

                    Label {
                        required property int index
                        required property string modelData
                        readonly property bool isChoice: index >= dialog.step.split(" ").length - dialog.choice.split(" ").length

                        textStyle: Label.Paragraph
                        weight: isChoice ? Theme.weightSemiBold : Theme.weightRegular
                        tone: isChoice ? Label.Normal : Label.Soft
                        text: modelData
                        Accessible.ignored: true
                    }
                }

                Accessible.role: Accessible.StaticText
                Accessible.name: dialog.step
            }

            // The buttons wrap when large text leaves them no room beside each other.
            Flow {
                width: column.room
                topPadding: Theme.space12
                spacing: Theme.space8
                layoutDirection: Qt.RightToLeft

                Button {
                    id: goOn

                    objectName: "keychainContinue"
                    variant: Button.Primary
                    text: "Continue"
                    onClicked: {
                        dialog.closedFromKeyboard = visualFocus
                        dialog.notices.actOnKeyring()
                        dialog.close()
                    }
                }
                Button {
                    objectName: "keychainNotNow"
                    text: "Not now"
                    onClicked: {
                        dialog.closedFromKeyboard = visualFocus
                        dialog.close()
                    }
                }
            }
        }
    }
}
