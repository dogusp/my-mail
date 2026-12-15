import QtQuick
import QtQuick.Controls.impl as Impl
import MyMail

// One of our SVG icons (app/resources/icons), drawn in `color`. The files are drawn in black on
// their own grid (16 px, 12 px for window glyphs); the tint is applied when the image is
// loaded, not per frame.
Impl.IconImage {
    id: icon

    // The icon's file name without extension, e.g. "window-close". Only the icons the
    // application ships are loaded; any other name draws nothing (and asks nothing of the
    // network or the disk).
    property string glyph
    // Every file in app/resources/icons, without extension. A test keeps this list, the files
    // and the module's resources the same.
    readonly property var shipped: [
        "check",
        "chevron-down",
        "chevron-left",
        "chevron-right",
        "error",
        "grip",
        "info",
        "lock",
        "mail",
        "more",
        "offline",
        "warning",
        "window-close",
        "window-maximize",
        "window-minimize",
        "window-restore"
    ]
    readonly property bool known: shipped.indexOf(glyph) >= 0
    // The edge length in pixels: Theme.iconSm, Theme.icon or Theme.iconLg.
    property int size: Theme.icon
    // A glyph that is not square (the drag grip) sets both.
    property int glyphWidth: size
    property int glyphHeight: size

    source: known ? Qt.resolvedUrl("../../resources/icons/" + glyph + ".svg") : ""
    sourceSize: Qt.size(glyphWidth, glyphHeight)
    width: glyphWidth
    height: glyphHeight
    color: Theme.muted
    fillMode: Image.PreserveAspectFit
    // IconImage ignores an empty source and keeps the last picture, so an icon whose glyph is
    // cleared or unknown would go on drawing the old one.
    visible: known

    Accessible.ignored: true
}
