import QtQuick
import QtQuick.Templates as T
import MyMail

// A link in our own interface (DESIGN §2.1 `link`): text only, in `accent`, underlined and
// `accentHover` under the pointer. It is as small as its words, with a pointer target at least
// 24 tall (§5). `strong` gives the 500 weight and `small` the 12 px size. A click acts without
// taking the focus (§4.3).
T.Button {
    id: control

    property bool small: false
    property bool strong: false

    implicitWidth: implicitContentWidth
    implicitHeight: Math.max(implicitContentHeight, Theme.space24)
    padding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    font.family: Theme.fontFamily
    font.pixelSize: small ? Theme.textSm : Theme.textMd
    font.weight: strong ? Theme.weightMedium : Theme.weightRegular
    font.underline: hovered

    contentItem: Text {
        id: words

        text: control.text
        textFormat: Text.PlainText
        font: control.font
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
        color: !control.enabled ? Theme.faint
             : control.hovered || control.down ? Theme.accentHover
             : Theme.link
    }

    background: Item {
        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusSmall
        }
    }

    ToolTip {
        objectName: "linkToolTip"
        visible: words.truncated && (control.hovered || control.visualFocus)
        text: control.text
    }

    // While a key is held it presses once. A press that is still shown is not begun again: its click would wait for the last of them.
    Keys.onReturnPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onSpacePressed: (event) => { event.accepted = hold.repeats(event) }
    Keys.onReleased: (event) => { event.accepted = event.isAutoRepeat && event.key === Qt.Key_Space }

    readonly property KeyHold hold: KeyHold {}

    Accessible.role: Accessible.Link
    Accessible.name: text
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
