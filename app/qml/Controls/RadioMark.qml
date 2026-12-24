import QtQuick
import MyMail

// The round mark of a choice (DESIGN §3.17): a 1.4 px `muted` ring, or `controlOn` with an `accentOn` dot.
Rectangle {
    id: mark

    property bool current: false

    implicitWidth: Theme.radioSize
    implicitHeight: Theme.radioSize
    radius: width / 2
    color: !current ? Theme.none : enabled ? Theme.controlOn : Theme.faint
    border.width: current ? 0 : Theme.checkBoxLine
    border.color: enabled ? Theme.muted : Theme.border
    border.pixelAligned: false

    Rectangle {
        visible: mark.current
        anchors.centerIn: parent
        width: Theme.radioDot
        height: Theme.radioDot
        radius: width / 2
        color: mark.enabled ? Theme.accentOn : Theme.window
    }

    Accessible.ignored: true
}
