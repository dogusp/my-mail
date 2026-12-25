import QtQuick
import MyMail

// The question before something that cannot be undone (DESIGN §3.12): the dialog frame at 440 wide
// without its header; the question in 18/600, what will happen in `textSoft`, smaller what else is so and, `muted`, what is
// always so (§3.27), and two buttons on the right, the act itself in `negative` words and Cancel, which has the focus. Enter on Cancel,
// Esc and Cancel itself change nothing.
Dialog {
    id: dialog

    property string message
    // What else is so, a line for each; and one remark after it.
    property string details
    property string remark
    property string actionText
    property string cancelText: "Cancel"
    // The safe answer is the main one ("Keep writing").
    property bool cancelPrimary: false

    // One that comes by itself, a moment after something was pressed: so long (ms) nothing is agreed to, as the second half of a double
    // click was meant for what was there before. It counts from `begin()`.
    property int rest: 0
    readonly property bool settled: !resting.running

    signal confirmed()

    function begin() {
        if (rest > 0)
            resting.restart()
    }

    function finish(run: bool, fromKeyboard: bool) {
        if (run && !settled)
            return
        closedFromKeyboard = fromKeyboard
        close()
        if (run)
            confirmed()
    }

    preferredWidth: Theme.confirmWidth
    initialFocusItem: cancel
    header: null

    contentItem: Column {
        topPadding: Theme.space20
        leftPadding: Theme.space24
        rightPadding: Theme.space24
        bottomPadding: Theme.space24
        spacing: Theme.space8

        readonly property real room: width - leftPadding - rightPadding

        Timer {
            id: resting

            interval: dialog.rest
        }

        Label {
            objectName: "confirmTitle"
            width: parent.room
            textStyle: Label.Xl
            text: dialog.title
            wrapMode: Text.Wrap
            Accessible.role: Accessible.Heading
        }

        Label {
            objectName: "confirmMessage"
            width: parent.room
            textStyle: Label.Paragraph
            tone: Label.Soft
            text: dialog.message
            wrapMode: Text.Wrap
        }

        Label {
            objectName: "confirmDetails"
            visible: text.length > 0
            width: parent.room
            textStyle: Label.Note
            tone: Label.Soft
            text: dialog.details
            wrapMode: Text.Wrap
        }

        Label {
            objectName: "confirmRemark"
            visible: text.length > 0
            width: parent.room
            textStyle: Label.Note
            tone: Label.Muted
            text: dialog.remark
            wrapMode: Text.Wrap
        }

        // The buttons wrap when large text leaves them no room beside each other.
        Flow {
            width: parent.room
            topPadding: Theme.space12
            spacing: Theme.space8
            layoutDirection: Qt.RightToLeft

            Button {
                id: cancel

                objectName: "confirmCancel"
                variant: dialog.cancelPrimary ? Button.Primary : Button.Secondary
                text: dialog.cancelText
                KeyNavigation.left: act
                KeyNavigation.backtab: act
                KeyNavigation.tab: act
                onClicked: dialog.finish(false, visualFocus)
            }

            Button {
                id: act

                objectName: "confirmAct"
                destructive: true
                text: dialog.actionText
                KeyNavigation.right: cancel
                KeyNavigation.tab: cancel
                KeyNavigation.backtab: cancel
                onClicked: dialog.finish(true, visualFocus)
            }
        }
    }
}
