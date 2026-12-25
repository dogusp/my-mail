import QtQuick
import MyMail

// The star of a contact (DESIGN §3.37): filled in `warning` when they are in Favourites. `starText` is what it says to a screen
// reader ("In Favourites", "Add to Favourites") and `starTip` what pressing it does, where that is more.
IconButton {
    id: star

    required property bool favourite
    required property string starText
    property string starTip

    visible: starText.length > 0
    implicitWidth: Theme.controlToastClose
    implicitHeight: Theme.controlToastClose
    iconName: favourite ? "star-on" : "star"
    idleColor: favourite ? Theme.warning : Theme.muted
    activeColor: favourite ? Theme.warning : Theme.text
    text: starTip.length > 0 ? starTip : starText

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: star
        on: star.favourite
    }

    Accessible.name: starText
    Accessible.description: starTip
}
