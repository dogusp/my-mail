import QtQuick
import QtQuick.Templates as T
import MyMail

// One mark of a message that is signed or encrypted (DESIGN §3.39): "Encrypted", "Signed by Priya Raman". A text button, 28 high,
// that opens what it means. Only its sign has a colour, and only when there is something to look at.
T.Button {
    id: mark

    // "", "warning" or "negative".
    property string tone
    property string glyph
    // What a screen reader says; the words themselves where nothing is added.
    property string spoken: text
    // The panel it opened is open.
    property bool shown: false

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Math.max(Theme.scaled(Theme.protectionMark), words.implicitHeight)
    leftPadding: Theme.space6
    rightPadding: Theme.space6
    topPadding: 0
    bottomPadding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        implicitWidth: Theme.iconRow + Theme.space6 + words.implicitWidth + Theme.space4 + Theme.iconSm
        implicitHeight: words.implicitHeight

        Icon {
            objectName: "markIcon"
            anchors.verticalCenter: parent.verticalCenter
            glyph: mark.glyph
            size: Theme.iconRow
            color: mark.tone === "warning" ? Theme.warning : mark.tone === "negative" ? Theme.negative : Theme.textSoft
        }

        AnyScriptLabel {
            id: words

            objectName: "markText"
            x: Theme.iconRow + Theme.space6
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - Theme.space4 - Theme.iconSm
            textStyle: Label.Md
            weight: Theme.weightMedium
            tone: Label.Soft
            text: mark.text
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        Icon {
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            glyph: "chevron-down"
            size: Theme.iconSm
            color: Theme.muted
        }
    }

    background: Item {
        Rectangle {
            objectName: "stateOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: mark.down ? Theme.press : mark.hovered || mark.shown ? Theme.hover : Theme.none
        }

        FocusRing {
            shown: mark.visualFocus
        }
    }

    Keys.onReturnPressed: (event) => { mark.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { mark.animateClick(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: spoken
    Accessible.description: "Opens details"
    Accessible.expandable: true
    Accessible.expanded: shown
    Accessible.focusable: true
    Accessible.onPressAction: mark.click()
}
