import QtQuick
import QtQuick.Effects
import MyMail

// The words beside the pointer while something is dragged (DESIGN §3.12, §3.43): what a drop would do. It lies over the whole window and is
// never outside of it; without words there is none.
Item {
    id: over

    property point at
    property string text
    // Which of the words are marked (MatchText).
    property string marks

    RectangularShadow {
        visible: label.visible
        anchors.fill: label
        radius: label.radius
        offset: Qt.vector2d(Theme.shadowPopupOffsetX, Theme.shadowPopupOffsetY)
        blur: Theme.shadowPopupBlur
        color: Theme.shadowPopupColor
    }

    Rectangle {
        id: label

        objectName: "dragLabel"
        visible: over.text.length > 0
        // Beside the pointer, and never outside the window.
        x: Math.max(0, Math.min(over.width - width, over.at.x + Theme.dragLabelOffset))
        y: Math.max(0, Math.min(over.height - height, over.at.y + Theme.dragLabelOffset))
        width: Math.min(words.x + words.implicitWidth + Theme.space12, over.width / 2)
        height: Theme.controlLg
        radius: Theme.radiusFloating
        color: Theme.raised
        border.width: Theme.borderWidth
        border.color: Theme.borderStrong

        Icon {
            x: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            glyph: "move"
        }

        MatchText {
            id: words

            objectName: "dragText"
            x: Theme.space12 + Theme.icon + Theme.space8
            width: parent.width - x - Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            pixelSize: Theme.textMd
            text: over.text
            marks: over.marks
        }
    }

    Accessible.ignored: true
}
