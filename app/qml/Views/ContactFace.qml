import QtQuick
import MyMail

// The picture of somebody in the contacts (DESIGN §3.37): their initials, or the people's sign for a group. A picture that is
// kept in a contact is never shown.
Avatar {
    id: face

    property bool group: false
    property int glyphSize: Theme.icon

    Icon {
        objectName: "groupSign"
        anchors.centerIn: parent
        glyph: face.group ? "people" : ""
        size: face.glyphSize
        color: face.textColor
    }
}
