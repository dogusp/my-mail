pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The ten colours of text (DESIGN §3.2), and Automatic, which is no colour at all. Arrows move,
// Enter or Space takes the colour, Esc closes; the focus goes back to where it was.
T.Popup {
    id: picker

    // The colour of the text, as `#rrggbb`; empty for Automatic, "mixed" for several.
    property string current
    readonly property list<color> colours: [Theme.inkBrown, Theme.inkGrey, Theme.inkRed, Theme.inkOrange,
        Theme.inkYellow, Theme.inkGreen, Theme.inkTeal, Theme.inkBlue, Theme.inkPurple, Theme.inkMagenta]
    readonly property list<string> names: ["Brown", "Grey", "Red", "Orange", "Yellow", "Green", "Teal", "Blue",
        "Purple", "Magenta"]
    readonly property int columns: 5
    // The colour the keys are on; `colours.length` is Automatic.
    property int index: 0
    property alias returnFocusTo: focusKeeper.returnFocusTo

    signal chosen(color colour)

    readonly property PopupName spokenName: PopupName {
        popup: picker
        name: "Text colour"
    }

    // Gives the focus back first (PopupFocus.leave()).
    function close() {
        keeper.close()
    }

    function chosenIndex(): int {
        for (let at = 0; at < colours.length; ++at) {
            if (colours[at].toString() === current)
                return at
        }
        return -1
    }

    function take(at: int) {
        chosen(at < colours.length ? colours[at] : Theme.none)
        close()
    }

    function move(step: int) {
        const last = colours.length
        if (index === last && step < 0)
            index = last - columns
        else if (step === columns && index >= last - columns)
            index = last
        else
            index = Math.max(0, Math.min(last, index + step))
        focusChoice()
    }

    function focusChoice() {
        const target = index < colours.length ? dots.itemAt(index) : automatic
        if (target)
            target.forceActiveFocus(Qt.TabFocusReason)
    }

    padding: Theme.menuPadding
    margins: Theme.space6
    modal: false
    focus: true
    closePolicy: keeper.leaving ? T.Popup.NoAutoClose : T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding

    onAboutToShow: {
        const window = parent ? parent.Window.window : null
        returnFocusTo = window ? window.activeFocusItem : null
        const at = chosenIndex()
        index = at >= 0 ? at : colours.length
    }
    // As soon as it has the focus itself, as in Dialog: a key pressed during the fade would be lost.
    onActiveFocusChanged: {
        if (activeFocus && !opened && !keeper.leaving)
            focusChoice()
    }
    onOpened: {
        if (!keeper.isInside())
            focusChoice()
    }
    // Whether it has the keys of the window; not while it fades away.
    readonly property bool engaged: keeper.engaged
    readonly property PopupFocus keeper: PopupFocus {
        id: focusKeeper

        popup: picker
        reason: Qt.PopupFocusReason
    }

    background: FloatingSurface {}

    contentItem: Column {
        spacing: Theme.menuGap

        Keys.onPressed: (event) => {
            const steps = { [Qt.Key_Left]: -1, [Qt.Key_Right]: 1, [Qt.Key_Up]: -picker.columns,
                            [Qt.Key_Down]: picker.columns }
            if (event.key in steps)
                picker.move(steps[event.key])
            else if (event.key === Qt.Key_Tab || event.key === Qt.Key_Backtab)
                picker.close()
            else
                return
            event.accepted = true
        }

        MenuLabel {
            text: "Text colour"
        }

        Grid {
            leftPadding: Theme.space6
            rightPadding: Theme.space6
            bottomPadding: Theme.space4
            columns: picker.columns
            spacing: Theme.space2

            Repeater {
                id: dots

                model: picker.colours

                delegate: FormatButton {
                    id: dot

                    required property int index
                    required property color modelData

                    objectName: "colour" + index
                    implicitWidth: Theme.controlLg
                    text: picker.names[index]
                    on: picker.current === modelData.toString()
                    onClicked: picker.take(index)

                    Rectangle {
                        anchors.centerIn: parent
                        width: Theme.colourDot
                        height: Theme.colourDot
                        radius: Theme.colourDot / 2
                        color: dot.modelData
                    }

                    Accessible.role: Accessible.RadioButton
                }
            }
        }

        MenuSeparator {
            width: parent.width
        }

        T.Button {
            id: automatic

            objectName: "colourAutomatic"
            width: parent.width
            implicitHeight: Theme.menuRowHeight
            leftPadding: Theme.space10
            text: "Automatic"
            hoverEnabled: true
            onClicked: picker.take(picker.colours.length)
            Keys.onReturnPressed: click()
            Keys.onEnterPressed: click()

            contentItem: Label {
                textStyle: Label.Base
                text: automatic.text
                Accessible.ignored: true
            }

            background: Rectangle {
                radius: Theme.radiusControl
                color: automatic.down ? Theme.press : automatic.hovered ? Theme.hover : Theme.none

                FocusRing {
                    shown: automatic.visualFocus
                    inside: true
                }
            }

            Accessible.role: Accessible.RadioButton
            Accessible.name: text
            readonly property SpokenCheck spokenCheck: SpokenCheck {
                button: automatic
                on: picker.current.length === 0
            }
        }
    }

    enter: Transition {
        NumberAnimation { property: "opacity"; from: 0; to: 1; duration: Theme.fadeNormal; easing.type: Theme.easeIn }
    }
    exit: Transition {
        NumberAnimation { property: "opacity"; from: 1; to: 0; duration: Theme.fadeNormal; easing.type: Theme.easeOut }
    }
}
