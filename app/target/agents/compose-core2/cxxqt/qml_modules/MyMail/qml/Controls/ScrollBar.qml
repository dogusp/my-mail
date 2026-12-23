import QtQuick
import QtQuick.Templates as T
import MyMail

// The scroll bar: a 6 px round handle in `muted`, inside a 10 px strip over the content's edge.
// It shows while the content scrolls or the pointer is over it, and fades 0.8 s later; `lasting` keeps
// it, where nothing else tells that there is more below. The handle
// never gets shorter than 32 px, so it can be grabbed in a list of 100 000 rows; pressing the
// strip jumps there. Keys scroll the content itself, so it is not a Tab stop.
T.ScrollBar {
    id: control

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    readonly property real length: horizontal ? availableWidth : availableHeight
    property bool lasting: false
    readonly property bool wanted: size < 1 && (lasting || active || hovered || pressed)

    padding: (Theme.scrollBarWidth - Theme.scrollBarHandle) / 2
    minimumSize: length > 0 ? Math.min(1, Theme.scrollBarMinHandle / length) : 0
    visible: policy !== T.ScrollBar.AlwaysOff && size < 1
    hoverEnabled: true

    contentItem: Rectangle {
        objectName: "scrollHandle"
        implicitWidth: Theme.scrollBarHandle
        implicitHeight: Theme.scrollBarHandle
        radius: Theme.scrollBarHandle / 2
        color: control.pressed || control.hovered ? Theme.textSoft : Theme.muted
        opacity: 0

        states: State {
            name: "shown"
            when: control.wanted

            PropertyChanges {
                control.contentItem.opacity: 1
            }
        }

        transitions: [
            Transition {
                from: "shown"

                SequentialAnimation {
                    PauseAnimation { duration: Theme.scrollBarHideDelay }
                    NumberAnimation { property: "opacity"; duration: Theme.fadeNormal; easing.type: Theme.easeOut }
                }
            }
        ]
    }

    background: Item {
        implicitWidth: Theme.scrollBarWidth
        implicitHeight: Theme.scrollBarWidth
    }

    Accessible.role: Accessible.ScrollBar
    Accessible.name: "Scroll bar"
}
