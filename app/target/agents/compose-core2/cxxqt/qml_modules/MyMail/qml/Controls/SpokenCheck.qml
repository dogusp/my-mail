import QtQuick
import QtQuick.Templates as T
import MyMail

// What a screen reader hears about a button that is on or off. Qt's own buttons write their native
// `checked` over `Accessible.checked` (QQuickAbstractButton), and ours never use the native one: a press
// only reports, the owner of the state decides. This says the owner's state again whenever Qt wrote its
// own, so a press that is refused is never heard as a change.
QtObject {
    id: spoken

    required property T.AbstractButton button
    // Whether it can be on at all: a plain button of the same kind cannot.
    property bool checkable: true
    required property bool on

    function say() {
        button.Accessible.checkable = checkable
        button.Accessible.checked = checkable && on
    }

    onCheckableChanged: say()
    onOnChanged: say()
    Component.onCompleted: say()

    readonly property Connections written: Connections {
        target: spoken.button.Accessible

        function onCheckableChanged() {
            spoken.say()
        }
        function onCheckedChanged() {
            spoken.say()
        }
    }
}
