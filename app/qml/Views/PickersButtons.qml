import QtQuick
import MyMail

// The foot of a picker's second step (DESIGN §3.13): Cancel and the step's own act, on the right;
// they wrap when large text leaves no room for both on a line.
Flow {
    id: foot

    property string actionText
    property bool ready: true

    signal cancelled()
    signal confirmed()

    topPadding: Theme.space4
    spacing: Theme.space8
    layoutDirection: Qt.RightToLeft

    Button {
        id: act

        objectName: "pickerAct"
        // Nothing to do yet: only the way out.
        visible: text.length > 0
        size: Button.Small
        variant: Button.Primary
        text: foot.actionText
        enabled: foot.ready
        KeyNavigation.backtab: cancel
        onClicked: foot.confirmed()
    }

    Button {
        id: cancel

        objectName: "pickerCancel"
        size: Button.Small
        text: "Cancel"
        KeyNavigation.tab: act.visible ? act : null
        onClicked: foot.cancelled()
    }
}
