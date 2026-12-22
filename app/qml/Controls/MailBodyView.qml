import QtQuick
import MyMail

// A message's HTML, locked down (ARCHITECTURE §7.2): the sanitised page the core calls `page`, in
// the theme's colours, or in the light ones when it stands on white `paper`. It is as high as the
// message, so what it is in scrolls; a message higher than `maximumHeight` scrolls in here, since
// every pixel of height costs memory on the way to the screen. Keys and turns of the wheel the page
// has no use for go on to the items around it.
//
// Tab goes in, from link to link, and out again. A link is only reported, by address, when it is
// chosen or pointed at. When the page cannot be shown it says why, with "Try again".
FocusScope {
    id: view

    property string page
    property bool paper: false
    // On top of the text size of the whole application.
    property real zoom: 1
    // What it stands on; `paper` has its own.
    property color ground: Theme.window
    property real maximumHeight: Math.max(minimumRoom, Window.height)

    // "empty", "loading", "shown" or "failed".
    readonly property string bodyState: mail.state
    readonly property bool shown: mail.state === "shown"

    signal linkActivated(string url)
    // The link under the pointer; empty when there is none any more.
    signal linkPointed(string url)
    // The menu key or the right button, at `position` in here; `url` is the link there, if any.
    signal contextMenuRequested(point position, string url, string selection)
    // What `find` found: how many places, and which of them is marked (from 1).
    signal found(int matches, int current)

    function selectAll() {
        if (shown)
            engine.triggerWebAction(selectAllAction)
    }

    function copy() {
        if (shown)
            engine.triggerWebAction(copyAction)
    }

    // Marks every place with `text` and goes to the next one; empty, it takes the marks away.
    function find(text: string, backwards: bool) {
        if (shown)
            engine.findText(text, backwards ? findBackwards : 0)
    }

    // The message as a PDF, for printing: `done` gets its bytes, none when it failed. It is printed
    // as it is shown, so a page that is to be on white paper is one with `paper`.
    function printToPdf(done: var) {
        if (shown)
            engine.printToPdf(done)
        else
            done(new ArrayBuffer(0))
    }

    // Scrolls a message that is higher than this view; false when it was at its end, or has none.
    function scrollPage(distance: real): bool {
        if (!shown || !scrolls)
            return false
        const end = contentHeight - engine.height
        const target = Math.max(0, Math.min(end, engine.scrollPosition.y + distance))
        if (Math.abs(target - engine.scrollPosition.y) < 1)
            return false
        mail.scroll(engine, 0, target - engine.scrollPosition.y)
        return true
    }

    // Qt's numbers, which only the engine's own module has names for: that module is loaded with the
    // first message, and this one with the window.
    readonly property int copyAction: 5
    readonly property int selectAllAction: 9
    readonly property int findBackwards: 1

    readonly property var engine: loader.item
    readonly property color background: paper ? Theme.paper : ground
    // Room for the notice and for a first look at a page in a window that is not up yet.
    readonly property real minimumRoom: Theme.space28 * 10
    readonly property bool scrolls: contentHeight > maximumHeight

    // How high the message is. The engine never says less than its own height, so it is asked with a
    // view of one pixel.
    property real contentHeight: 0
    property bool measuring: false
    // Whether it said so while it was asked; if not, the answer is still to come.
    property bool sized: false
    property real lastWidth: 0
    // The engine tells a new size of the page only together with one of its view: a pixel less or
    // more makes it tell what the pictures that came since have changed.
    property bool nudged: false
    readonly property int patientAsks: 20
    property int asking: 0
    readonly property real pageZoom: Math.max(0.25, Math.min(5, zoom * Theme.textScale))
    readonly property int settleTime: 32
    readonly property int frameTime: 16
    // A page as high as the one before says nothing: it has had its time after it is all there, or,
    // when its pictures are slow, after this.
    readonly property int patience: 120
    readonly property int longPatience: 1500
    property bool pageLoaded: false

    implicitHeight: mail.state === "failed" ? notice.implicitHeight
                  : mail.state === "empty" ? 0
                  : Math.min(contentHeight, maximumHeight)

    // Everything the page depends on: any change of it loads it again, once.
    readonly property var inputs: [page, paper, background, Theme.textSoft, Theme.link, Theme.dark]

    onInputsChanged: loading.restart()
    Component.onCompleted: load()
    Component.onDestruction: if (pointedUrl.length > 0) linkPointed("")

    property string pointedUrl

    onPointedUrlChanged: linkPointed(pointedUrl)

    function load() {
        loading.stop()
        mail.show(page, background, paper ? Theme.paperText : Theme.textSoft,
                  paper ? Theme.paperLink : Theme.link, !paper && Theme.dark)
    }

    function start() {
        if (loader.item || mail.state !== "loading")
            return
        const profile = mail.startEngine()
        if (profile)
            loader.setSource("MailEngineView.qml", {
                profile: profile,
                body: mail,
                wantedZoom: Qt.binding(() => view.pageZoom),
                backgroundColor: Qt.binding(() => view.background)
            })
    }

    function measure() {
        measuring = true
        sized = false
        wait(pageLoaded ? patience : longPatience)
    }

    function wait(time: int) {
        measured.interval = time
        measured.restart()
    }

    // Wider, the page may be shorter, and in another zoom it has another height.
    onWidthChanged: {
        if (shown && width > lastWidth)
            measuringAgain.restart()
        lastWidth = width
    }
    onPageZoomChanged: if (shown) measuringAgain.restart()

    MailBody {
        id: mail

        onAddressChanged: {
            view.pageLoaded = false
            view.asking = 0
        }
        onStateChanged: {
            if (state !== "shown")
                view.pointedUrl = ""
            if (state === "failed" || state === "empty")
                view.held = false
            view.start()
        }
    }

    Timer {
        id: loading

        interval: 0
        onTriggered: view.load()
    }

    Timer {
        id: measuringAgain

        interval: 150
        onTriggered: if (view.shown) view.measure()
    }

    Timer {
        id: nudging

        interval: 100
        onTriggered: {
            view.nudged = !view.nudged
            if (view.asking > 0 && view.contentHeight <= 2) {
                --view.asking
                restart()
            }
        }
    }

    Timer {
        id: measured

        // Set by `wait`.
        onTriggered: {
            view.contentHeight = view.engine.contentsSize.height
            // Without an answer there is nothing in it, or a busy computer is late: it is asked again
            // for a while, and what comes later makes it higher.
            if (!view.sized) {
                view.asking = view.patientAsks
                nudging.restart()
            }
            view.sized = true
            view.measuring = false
            view.fit()
            view.lookSoon()
        }
    }

    // --- The engine's size ---------------------------------------------------------------------------
    //
    // With every change of it the engine's view is empty until the page is drawn again, and an empty
    // one is a hole in the window. So a page that is shown is held on screen as it is, the engine gets
    // its size behind that, and it is let go when the page is drawn.

    readonly property size wantedSize: Qt.size(width, measuring ? 1
        : Math.max(nudged ? 2 : 1, Math.min(height, maximumHeight) - (nudged ? 1 : 0)))
    property bool held: false
    property bool fits: false
    property real lookedSince: 0
    // The engine may take a moment to begin with a new size, and shows the old page until then.
    readonly property int steadyLooks: 4
    property int drawnLooks: 0

    onWantedSizeChanged: fit()

    function fit() {
        fits = loader.width === wantedSize.width && loader.height === wantedSize.height
        if (fits)
            return
        if (shown && !held) {
            if (!holding.running)
                holdPage()
            return
        }
        loader.width = wantedSize.width
        loader.height = wantedSize.height
        fits = true
        lookSoon()
    }

    function holdPage() {
        still.width = loader.width
        still.height = loader.height
        still.scheduleUpdate()
        holding.restart()
    }

    function pageHeld() {
        holding.stop()
        held = true
        fit()
        lookSoon()
    }

    function lookSoon() {
        lookedSince = Date.now()
        drawnLooks = 0
        looking.restart()
    }

    function pageLooked(drawn: bool) {
        if (measuring || !fits)
            return
        drawnLooks = drawn ? drawnLooks + 1 : 0
        if (drawnLooks < steadyLooks && Date.now() - lookedSince < longPatience) {
            looking.restart()
            return
        }
        held = false
        mail.drawn()
    }

    // The page is held when its picture is taken; where Qt draws without a graphics card it takes
    // none, and does not say so.
    Timer {
        id: holding

        interval: 50
        onTriggered: view.pageHeld()
    }

    Timer {
        id: looking

        interval: view.frameTime
        onTriggered: if (view.engine) mail.look(view.engine)
    }

    Loader {
        id: loader

        objectName: "mailEngine"
        focus: true
        visible: mail.state !== "failed"
    }

    Connections {
        target: loader.item
        ignoreUnknownSignals: true

        // The new page is here, at whatever height the one before had.
        function onTitleChanged() {
            if (mail.state === "loading")
                view.measure()
        }

        // Its title may be that of the page before.
        function onPageLoaded() {
            view.pageLoaded = true
            nudging.restart()
            if (mail.state !== "loading" || view.sized && !view.measuring)
                return
            if (!view.measuring)
                view.measure()
            else if (!view.sized)
                view.wait(view.patience)
        }

        // Pictures come in.
        function onLoadProgressChanged() {
            if (!nudging.running)
                nudging.start()
        }

        function onContentsSizeChanged() {
            if (view.measuring) {
                // As high as its view, it is not laid out yet, or has nothing in it.
                view.sized = view.engine.contentsSize.height > 1
                view.wait(view.sized ? view.settleTime
                    : view.pageLoaded ? view.patience : view.longPatience)
            } else if (!view.sized) {
                view.measure()
            } else {
                view.contentHeight = view.engine.contentsSize.height
            }
        }

        function onLooked(drawn: bool) {
            view.pageLooked(drawn)
        }

        function onLinkClicked(url: string) {
            const link = view.shown ? mail.link(url) : ""
            if (link !== "")
                view.linkActivated(link)
        }

        function onLinkHoveredOver(url: string) {
            view.pointedUrl = view.shown ? mail.link(url) : ""
        }

        function onMenuRequested(position: point, url: string, selection: string) {
            if (view.shown)
                view.contextMenuRequested(position, mail.link(url), selection)
        }

        function onScrollPositionChanged() {
            scrolling.restart()
        }

        function onFindTextFinished(result: var) {
            view.found(result.numberOfMatches, result.activeMatch)
        }
    }

    // Until the page is drawn there is its ground, and never the page before or a flash of white.
    Rectangle {
        objectName: "mailCover"
        width: parent.width
        // The engine's view is never lower than a pixel.
        height: Math.max(1, parent.height)
        color: view.background
        visible: mail.state === "loading" || view.held
    }

    ShaderEffectSource {
        id: still

        objectName: "mailStill"
        sourceItem: loader
        live: false
        visible: view.held && mail.state === "shown"
        onScheduledUpdateCompleted: if (holding.running) view.pageHeld()
    }

    ScrollBar {
        id: vertical

        objectName: "mailScrollBar"
        orientation: Qt.Vertical
        anchors.right: parent.right
        height: parent.height
        size: view.shown && view.scrolls ? height / view.contentHeight : 1
        active: hovered || pressed || scrolling.running
        onPositionChanged: {
            if (pressed)
                mail.scroll(view.engine, 0, position * view.contentHeight - view.engine.scrollPosition.y)
        }
    }

    Binding {
        target: vertical
        property: "position"
        value: view.shown && view.scrolls ? view.engine.scrollPosition.y / view.contentHeight : 0
        when: !vertical.pressed
        restoreMode: Binding.RestoreNone
    }

    ScrollBar {
        id: horizontal

        readonly property real pageWidth: view.shown ? view.engine.contentsSize.width : 0

        objectName: "mailWideScrollBar"
        orientation: Qt.Horizontal
        anchors.bottom: parent.bottom
        width: parent.width
        size: pageWidth > width + 1 ? width / pageWidth : 1
        active: hovered || pressed || scrolling.running
        onPositionChanged: {
            if (pressed)
                mail.scroll(view.engine, position * pageWidth - view.engine.scrollPosition.x, 0)
        }
    }

    Binding {
        target: horizontal
        property: "position"
        value: horizontal.size < 1 ? view.engine.scrollPosition.x / horizontal.pageWidth : 0
        when: !horizontal.pressed
        restoreMode: Binding.RestoreNone
    }

    // The scroll bars show while the page scrolls, as they do elsewhere.
    Timer {
        id: scrolling

        interval: view.settleTime
    }

    // The keyboard is in the message.
    property bool byKeyboard: false

    onActiveFocusChanged: byKeyboard = activeFocus && !press.active

    // Over the engine, which keeps to itself what it is given.
    Item {
        anchors.fill: parent

        PointHandler {
            id: press

            onActiveChanged: if (active) view.byKeyboard = false
        }
    }

    FocusRing {
        objectName: "mailFocus"
        shown: view.activeFocus && view.byKeyboard && view.shown
        targetRadius: Theme.radiusSmall
    }

    Column {
        id: notice

        objectName: "mailNotice"
        width: parent.width
        topPadding: Theme.space12
        spacing: Theme.space12
        visible: mail.state === "failed"

        Label {
            width: parent.width
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            weight: Theme.weightMedium
            text: "Couldn't load this message."
        }

        Label {
            objectName: "mailReason"
            width: parent.width
            wrapMode: Text.Wrap
            textStyle: Label.Paragraph
            tone: Label.Soft
            text: mail.reason
        }

        Button {
            objectName: "mailRetry"
            size: Button.Small
            leftPadding: Theme.space14
            rightPadding: Theme.space14
            visible: mail.canRetry
            text: "Try again"
            onClicked: mail.retry()
        }
    }
}
