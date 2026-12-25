import QtQuick
import MyMail

// What the main window, a message's and a draft's have in common: the frame round a window that draws its own title bar, as
// each system has it (DESIGN §3.1, §3.45, §3.46). With the desktop's title bar the desktop draws all of that.
//
// On Linux the window has no frame of the system and draws a line and, where a compositor can show them, round corners. On
// Windows the line is ours, corners and shadow are the system's (`WindowChrome`). On a Mac all of it is the system's, its
// buttons included: the window only reaches under them.
Window {
    id: window

    // Floating windows have a frame line; maximised and full-screen ones touch the screen's edges and have none.
    readonly property bool floating: Session.ownTitleBar && Session.system !== "macos"
                                     && visibility !== Window.Maximized && visibility !== Window.FullScreen
    readonly property bool rounded: floating && (Session.system === "windows" ? systemChrome.corners : Session.compositing)
    readonly property int frameWidth: floating ? Theme.borderWidth : 0
    // The size it opens with; less where the screen has no room for it.
    required property size firstSize
    readonly property rect opening: systemChrome.opening(window, firstSize)
    // How small it may be made. Where the screen has not even that much room, at a high scaling, it may be as small as the
    // screen: else it would open larger, with its lower end out of reach.
    required property size leastSize
    readonly property size fittingLeast: leastOn(Screen.width, Screen.height)
    // What the system does for it.
    readonly property alias chrome: systemChrome
    // Where Windows finds the maximise button, in pixels of the window.
    readonly property rect maximiseRect: Session.system === "windows" && Session.ownTitleBar && !systemChrome.covered
        ? Qt.rect(width - frameWidth - 2 * Theme.captionButtonWidth, frameWidth, Theme.captionButtonWidth, Theme.captionButtonHeight)
        : Qt.rect(0, 0, 0, 0)
    // The screen's pixels in one of the window's. The window's own, which also changes when its screen gets another scaling;
    // `Screen.devicePixelRatio` tells only of another screen. The tests set it.
    property real scaling: window.devicePixelRatio

    // Asked again for every size of the screen: the window can move to another one, or its screen be scaled anew.
    function leastOn(screenWidth: real, screenHeight: real): size {
        return screenWidth > 0 && screenHeight > 0 ? systemChrome.fitting(window, leastSize) : leastSize
    }

    // Windows has the button's place in the screen's pixels, so it changes with either.
    function placeMaximise() {
        systemChrome.placeMaximise(maximiseRect, scaling)
    }

    width: opening.width
    height: opening.height
    minimumWidth: fittingLeast.width
    // Never more than it is made with, or Qt would make it larger at once.
    minimumHeight: placed ? Math.min(fittingLeast.height, opening.height) : fittingLeast.height
    flags: !Session.ownTitleBar ? Qt.Window
         : Session.system === "macos" ? Qt.Window | Qt.ExpandedClientAreaHint | Qt.NoTitleBarBackgroundHint
         : Session.system === "windows" ? Qt.Window | Qt.FramelessWindowHint | Qt.WindowSystemMenuHint
                                          | Qt.WindowMinMaxButtonsHint | Qt.WindowCloseButtonHint
         : Qt.Window | Qt.FramelessWindowHint
    // On Linux the window always has an alpha channel (a window cannot gain one after it was created, and an X11 compositor may
    // start at any time); its frame fills it and draws its shape. With a compositor the corners outside the frame are
    // see-through. Without one (X11) they would show black, so the frame is square and covers every pixel. Elsewhere the
    // system cuts the corners itself.
    color: Session.system === "linux" ? Theme.none : Theme.window

    // A window's handle is there once it shows; the system's part of it is looked at again when its state changes.
    onVisibilityChanged: if (window.visible) systemChrome.dress(window, Session.ownTitleBar)
    onMaximiseRectChanged: placeMaximise()
    onScalingChanged: placeMaximise()

    // Elsewhere a window's place is the desktop's to choose. A Mac has it from Qt, which would not count what it adds above the
    // window: a large one would begin over the screen's upper edge.
    readonly property bool placed: Session.ownTitleBar && Session.system === "macos"

    Binding on x {
        when: window.placed
        value: window.opening.x
        restoreMode: Binding.RestoreNone
    }
    Binding on y {
        when: window.placed
        value: window.opening.y
        restoreMode: Binding.RestoreNone
    }

    WindowChrome {
        id: systemChrome

        // The handle is another one after the flags have changed, or its frame is.
        readonly property bool wanted: Session.ownTitleBar
        // Something else stands where the window's buttons are.
        property bool covered: false

        onWantedChanged: Qt.callLater(() => { if (window.visible) systemChrome.dress(window, systemChrome.wanted) })
        onDressed: window.placeMaximise()
    }
}
