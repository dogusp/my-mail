import QtQuick
import QtQuick.Effects
import MyMail

// The ground of everything that floats above the window (DESIGN §2.9): a 1 px `borderStrong`
// outline and a shadow. Menus, popups, tooltips and toasts are `raised` with `radiusFloating` and `shadowPopup`;
// dialogs are `pane` with `radiusLarge` and `shadowDialog`.
Item {
    id: surface

    enum Elevation {
        Popup,
        Dialog
    }

    property int elevation: FloatingSurface.Popup
    readonly property bool dialog: elevation === FloatingSurface.Dialog
    readonly property alias shape: shape

    // The shadow, under the surface. Shader effects need the GPU scene graph; with Qt's
    // software renderer the shadow is missing but the surface itself is still drawn.
    MultiEffect {
        objectName: "shadow"
        source: shadowSource
        anchors.fill: shadowSource
        autoPaddingEnabled: true
        blurMax: Theme.shadowBlurMax
        shadowEnabled: true
        shadowColor: surface.dialog ? Theme.shadowDialogColor : Theme.shadowPopupColor
        shadowBlur: (surface.dialog ? Theme.shadowDialogBlur : Theme.shadowPopupBlur) / Theme.shadowBlurMax
        shadowHorizontalOffset: surface.dialog ? Theme.shadowDialogOffsetX : Theme.shadowPopupOffsetX
        shadowVerticalOffset: surface.dialog ? Theme.shadowDialogOffsetY : Theme.shadowPopupOffsetY
    }

    // The shape that casts the shadow; the effect draws it, hidden under the surface.
    Rectangle {
        id: shadowSource

        anchors.fill: parent
        radius: shape.radius
        color: shape.color
        visible: false
    }

    Rectangle {
        id: shape

        anchors.fill: parent
        radius: surface.dialog ? Theme.radiusLarge : Theme.radiusFloating
        color: surface.dialog ? Theme.pane : Theme.raised
        border.width: Theme.floatingFrame
        border.color: Theme.borderStrong
    }
}
