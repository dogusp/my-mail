import QtQuick
import MyMail

// A message's HTML, locked down (ARCHITECTURE §7.2): the sanitised page the core calls `page`, in
// the theme's colours, or in the light ones when it stands on white `paper`; `darkened`, the engine turns
// those dark while it draws, and the page stays as it is. It is as high as the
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
    property bool darkened: false
    // On top of the text size of the whole application.
    property real zoom: 1
    // What it stands on; `paper` has its own.
    property color ground: Theme.pane
    property real maximumHeight: Math.max(minimumRoom, Window.height)
    // The search whose words are marked, `Search` or null: `marksOf` says where they are, and has another
    // answer when `marking` changes.
    property var search: null

    // "empty", "loading", "shown" or "failed".
    readonly property string bodyState: mail.state
    readonly property bool shown: mail.state === "shown"

    // Pictures are left out because other messages of the conversation have the room for them.
    readonly property bool starved: mail.starved
    // The keyboard is in it or some of it is selected: it is not to be taken away.
    readonly property bool inUse: activeFocus || selected
    property bool selected: false
    // How far the page is scrolled in here. Set before it is shown, it begins there.
    property point place: Qt.point(0, 0)

    // Loads a page that lacks pictures again, for the room there is now. Only when the reader `asked`
    // may that fetch any once more.
    function feed(asked: bool) {
        mail.feed(asked)
    }

    // The page is over, before this view is destroyed: its room is free at once.
    function close() {
        loading.stop()
        mail.show("", background, background, background, background, false)
    }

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
        wanted = -1
        if (!shown || !scrolls)
            return false
        const end = contentHeight - engine.height
        const target = Math.max(0, Math.min(end, engine.scrollPosition.y + distance))
        if (Math.abs(target - engine.scrollPosition.y) < 1)
            return false
        mail.scroll(engine, 0, target - engine.scrollPosition.y)
        return true
    }

    // Brings `y` of the message to the top of this view. The engine moves the page by a distance, and later:
    // one move at a time, and the next from where that one ended, or quick jumps would add up to another place.
    function scrollTo(y: real) {
        if (!shown || !scrolls)
            return
        wanted = Math.max(0, y)
        movesLeft = mostMoves
        if (!arriving.running)
            approach()
    }

    function approach() {
        const target = Math.min(contentHeight - engine.height, wanted)
        const distance = target - engine.scrollPosition.y
        if (!shown || Math.abs(distance) < 2 || movesLeft === 0) {
            wanted = -1
            return
        }
        --movesLeft
        mail.scroll(engine, 0, distance)
        arriving.interval = answerTime
        arriving.restart()
    }

    // Where `scrollTo` is going; -1 when it is there.
    property real wanted: -1
    property int movesLeft: 0
    readonly property int mostMoves: 10
    // A page that did not move in this time will not.
    readonly property int answerTime: 200

    // Qt's numbers, which only the engine's own module has names for: that module is loaded with the
    // first message, and this one with the window.
    readonly property int copyAction: 5
    readonly property int selectAllAction: 9
    readonly property int findBackwards: 1

    readonly property var engine: loader.item
    readonly property bool dark: paper && darkened
    readonly property color pageGround: paper ? Theme.paper : ground
    // As it is on screen.
    readonly property color background: dark ? Theme.paperDark : pageGround
    // Room for the notice and for a first look at a page in a window that is not up yet.
    readonly property real minimumRoom: Theme.space28 * 10
    readonly property bool scrolls: contentHeight > maximumHeight

    // How high the message is. The engine never says less than its own height, so it is asked with a
    // view of one pixel.
    property real contentHeight: 0
    property bool measuring: false
    // Whether it said so while it was asked; if not, the answer is still to come.
    property bool sized: false
    readonly property bool laidOut: sized && !measuring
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
    // From a new zoom until the page is in it. A lower height it tells only while its view is one pixel high, and on a busy
    // computer it comes to its new zoom long after it was given: it is asked for that, each time after twice as long, and
    // measured then. One that never says so is measured once and left alone.
    property bool zooming: false
    property int zoomAsks: 0
    readonly property int patientZoomAsks: 8
    property bool pageLoaded: false
    // On its way to a new zoom or width the engine may tell a height between, and would tell a lower one only while its view is one pixel
    // high. So the page itself is asked before a height counts, and measured on when it says another, each time for twice as long.
    property int doubts: 0
    readonly property int mostDoubts: 6
    // What is asked while one height is looked for is not answered for the next.
    property int measureRound: 0

    implicitHeight: mail.state === "failed" ? notice.implicitHeight
                  : mail.state === "empty" ? 0
                  : Math.min(contentHeight, maximumHeight)

    // Everything the page depends on: any change of it loads it again, once.
    readonly property var inputs: [page, paper, pageGround, Theme.textSoft, Theme.link, Theme.dark]

    // Another page begins at its top.
    onPageChanged: if (shown) place = Qt.point(0, 0)
    onInputsChanged: loading.restart()
    Component.onCompleted: load()
    Component.onDestruction: if (pointedUrl.length > 0) linkPointed("")

    // --- The words that were searched for ------------------------------------------------------------
    //
    // The page's text is read, the search says where its words are in it, as in a plain message, and
    // they are marked there. A page has no marks to begin with, and without a search nothing is done.

    readonly property int marking: search ? search.marking : -1
    readonly property bool searching: search ? search.active : false
    readonly property color band: dark ? Theme.paperDarkSelection : paper ? Theme.paperSelection : Theme.selection
    property bool marked: false
    // What is asked of a page that is gone, or of a search that is over, is not answered any more.
    property int markRound: 0

    onMarkingChanged: mark()
    onSearchingChanged: mark()
    onBandChanged: mark()

    function mark() {
        const round = ++markRound
        // The state itself: `shown` may not have followed it yet.
        if (mail.state !== "shown" || !searching && !marked)
            return
        if (!searching) {
            showMarks("")
            return
        }
        engine.runBeside(mail.readTextScript(), (text) => {
            if (round === view.markRound && mail.state === "shown" && view.searching
                    && typeof text === "string")
                view.showMarks(view.search.marksOf("body", text))
        })
    }

    function showMarks(marks: string) {
        if (marks.length === 0 && !marked)
            return
        marked = marks.length > 0
        engine.runBeside(mail.showMarksScript(marks, band, paper && !dark ? Theme.paperText : Theme.textSoft),
                         () => {})
    }

    property string pointedUrl

    onPointedUrlChanged: linkPointed(pointedUrl)

    function load() {
        loading.stop()
        mail.show(page, pageGround, paper ? Theme.paperText : Theme.textSoft,
                  paper ? Theme.paperLink : Theme.link, Theme.borderStrong, !paper && Theme.dark)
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
                darkened: Qt.binding(() => view.dark),
                backgroundColor: Qt.binding(() => view.background)
            })
    }

    function measure() {
        measuring = true
        sized = false
        doubts = 0
        ++measureRound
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
    onPageZoomChanged: {
        if (!shown)
            return
        zooming = true
        zoomAsks = 0
        askZoomIn(measuringAgain.interval)
    }

    function askZoomIn(time: int) {
        zoomingAgain.interval = time
        zoomingAgain.restart()
    }

    function askZoom() {
        if (!shown || !zooming)
            return
        if (zoomAsks >= patientZoomAsks) {
            zooming = false
            measure()
            return
        }
        ++zoomAsks
        // Asked again by then, also when no answer comes.
        askZoomIn(measuringAgain.interval * Math.pow(2, zoomAsks))
        engine.askWidth((wide) => {
            // The page tells whole pixels of its own.
            if (!view.shown || !view.zooming || !(Math.abs(wide * view.pageZoom - view.engine.width) <= view.pageZoom))
                return
            view.zooming = false
            zoomingAgain.stop()
            view.measure()
        })
    }

    MailBody {
        id: mail

        onAddressChanged: {
            view.pageLoaded = false
            view.selected = false
            view.marked = false
            view.wanted = -1
            view.zooming = false
            zoomingAgain.stop()
            ++view.markRound
            view.asking = 0
        }
        onStateChanged: {
            if (state !== "shown")
                view.pointedUrl = ""
            if (state === "failed" || state === "empty")
                view.held = false
            if (state === "shown" && (view.place.x > 0 || view.place.y > 0))
                mail.scroll(view.engine, view.place.x - view.engine.scrollPosition.x,
                            view.place.y - view.engine.scrollPosition.y)
            view.start()
            view.mark()
        }
    }

    Timer {
        id: loading

        interval: 0
        onTriggered: view.load()
    }

    Timer {
        id: arriving

        onTriggered: if (view.wanted >= 0) view.approach()
    }

    Timer {
        id: measuringAgain

        interval: 150
        onTriggered: if (view.shown) view.measure()
    }

    Timer {
        id: zoomingAgain

        // Set by `askZoomIn`.
        onTriggered: view.askZoom()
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
        onTriggered: view.believe()
    }

    function believe() {
        // A new page is not shown before it is measured, and has no height before that.
        if (mail.state !== "shown" || !measuring || doubts >= mostDoubts) {
            endMeasuring()
            return
        }
        const round = measureRound
        const time = patience * Math.pow(2, doubts)
        ++doubts
        // Without an answer it is asked again.
        wait(time)
        engine.askHeight((high) => {
            if (round !== view.measureRound || !view.measuring || mail.state !== "shown")
                return
            // The page tells whole pixels of its own.
            if (Math.abs(high * view.pageZoom - view.engine.contentsSize.height) <= view.pageZoom + 1) {
                view.endMeasuring()
                return
            }
            // It says what has changed only together with its size.
            view.nudged = !view.nudged
        })
    }

    function endMeasuring() {
        measured.stop()
        ++measureRound
        contentHeight = engine.contentsSize.height
        // Without an answer there is nothing in it, or a busy computer is late: it is asked again
        // for a while, and what comes later makes it higher.
        if (!sized) {
            asking = patientAsks
            nudging.restart()
        }
        sized = true
        measuring = false
        fit()
        lookSoon()
    }

    // --- The engine's size ---------------------------------------------------------------------------
    //
    // With every change of it the engine's view is empty until the page is drawn again, and an empty
    // one is a hole in the window. So a page that is shown is held on screen as it is, the engine gets
    // its size behind that, and it is let go when the page is drawn.

    readonly property size wantedSize: Qt.size(width, measuring ? (nudged ? 2 : 1)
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
            // What came after the page was shown was not read then.
            view.mark()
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
                view.sized = view.engine.contentsSize.height > 2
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

        function onLinkClicked(link: url) {
            const address = view.shown ? mail.link(link) : ""
            if (address !== "")
                view.linkActivated(address)
        }

        function onLinkHoveredOver(link: url) {
            view.pointedUrl = view.shown ? mail.link(link) : ""
        }

        function onMenuRequested(position: point, link: url, selection: string) {
            if (view.shown)
                view.contextMenuRequested(position, mail.link(link), selection)
        }

        function onScrollPositionChanged() {
            scrolling.restart()
            if (arriving.running) {
                arriving.interval = view.settleTime
                arriving.restart()
            }
            if (view.shown)
                view.place = Qt.point(view.engine.scrollPosition.x, view.engine.scrollPosition.y)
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
            if (!pressed)
                return
            view.wanted = -1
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

    onActiveFocusChanged: {
        byKeyboard = activeFocus && !press.active
        // Something can only be selected with the focus here. Until the page has answered, it is.
        if (activeFocus || !shown)
            return
        const page = mail.address
        selected = true
        engine.askSelected((some) => {
            if (page === mail.address)
                view.selected = some
        })
    }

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
