import QtQuick
import MyMail

// The app's own mark (DESIGN §2.11): a letter coming out of its envelope, on a tile in the accent. The drawing
// of the package's icon (packaging/flatpak), in the colours of the theme and of the accent chosen.
Rectangle {
    id: mark

    implicitWidth: Theme.appMarkSize
    implicitHeight: Theme.appMarkSize
    radius: Theme.radiusTile
    color: Theme.accentFill
    Accessible.ignored: true

    Icon {
        objectName: "markLetter"
        glyph: "app-mark-letter"
        size: mark.width
        color: Theme.accentOn
    }

    Icon {
        objectName: "markLines"
        glyph: "app-mark-lines"
        size: mark.width
        color: Theme.accentFill
    }

    Icon {
        objectName: "markEnvelope"
        glyph: "app-mark-envelope"
        size: mark.width
        color: Theme.appMarkEnvelope
    }
}
