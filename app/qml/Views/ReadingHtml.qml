pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// An HTML body (DESIGN §3.1): as wide as the pane, in the theme's colours; one with colours of its
// own on white "paper", at most 600 wide; `darkened`, that and the page on it are dark. `htmlView` draws it, locked down
// (MailBodyView); it is as high as the message, so the pane scrolls. Only a message higher than the
// window scrolls in the view as well: `pageView` is there for the pane to do both as one.
//
// A view costs a process and its pictures, so there is one only while the page is `live`. Without it the
// place stays as high as the page was, and the next view goes on where this one was.
Item {
    id: body

    // The core's name for the sanitised page; never the page itself, and never an address.
    required property string page
    required property bool paper
    property bool darkened: false
    required property real zoom
    required property Component htmlView
    // The search whose words the view marks; null where there is none.
    property var search: null
    // What the page stands on.
    property color ground: Theme.pane
    property bool live: true

    signal linkActivated(string url)
    signal linkPointed(string url)

    readonly property int paperWidth: Math.round(Theme.bodyMaxWidth * Theme.textScale * Math.max(1, zoom))
    readonly property var pageView: view.item
    // Why a page cannot be shown is said by the view in the theme's colours, not on paper.
    readonly property bool usesPaper: paper && pageView?.bodyState !== "failed"

    // The first page is not drawn yet; the engine takes a moment to start. A page that takes the place
    // of one that was drawn never waits: the view holds the old one until then.
    readonly property bool waiting: !drawn && page.length > 0
        && (!built || pageView?.bodyState === "loading" || pageView?.bodyState === "empty")
    property bool drawn: false
    readonly property string viewState: pageView?.bodyState ?? ""

    property bool built: false
    // How high the page was, and how far it was scrolled in the view.
    property real keptHeight: 0
    property point keptPlace: Qt.point(0, 0)
    readonly property bool measured: view.item !== null && (drawn || page.length === 0
        || (view.item as Item).implicitHeight > Theme.space2)

    onLiveChanged: build()
    Component.onCompleted: build()

    function build() {
        if (built === live)
            return
        if (!live) {
            if (drawn) {
                keptHeight = view.height
                keptPlace = pageView?.place ?? keptPlace
            }
            pageView?.close?.()
            drawn = false
        }
        built = live
    }

    onViewStateChanged: if (built && (viewState === "shown" || viewState === "failed")) drawn = true

    implicitHeight: sheet.height

    Rectangle {
        id: sheet

        objectName: "bodyPaper"
        width: body.usesPaper ? Math.min(parent.width, body.paperWidth) : parent.width
        height: view.y + view.height + (body.usesPaper ? Theme.paperPaddingBottom : 0)
        radius: body.usesPaper ? Theme.radiusCard : 0
        color: !body.usesPaper ? Theme.none : body.darkened ? Theme.paperDark : Theme.paper

        Loader {
            id: view

            objectName: "htmlLoader"
            x: body.usesPaper ? Theme.paperPaddingLeft : 0
            y: body.usesPaper ? Theme.paperPaddingTop : 0
            width: sheet.width - x - (body.usesPaper ? Theme.paperPaddingRight : 0)
            height: body.measured ? (item as Item).implicitHeight : body.keptHeight
            active: body.built
            sourceComponent: body.htmlView
        }
    }

    Binding { target: view.item; property: "page"; value: body.page; when: view.item }
    Binding { target: view.item; property: "paper"; value: body.paper; when: view.item }
    Binding { target: view.item; property: "darkened"; value: body.paper && body.darkened; when: view.item }
    Binding { target: view.item; property: "ground"; value: body.ground; when: view.item }
    Binding { target: view.item; property: "zoom"; value: body.zoom; when: view.item }
    // Once: from then on it is the view's own.
    Binding { target: view.item; property: "place"; value: body.keptPlace; when: view.item && body.waiting; restoreMode: Binding.RestoreNone }
    Binding { target: view.item; property: "search"; value: body.search; when: view.item }

    Connections {
        target: view.item

        function onLinkActivated(url: string) {
            body.linkActivated(url)
        }

        function onLinkPointed(url: string) {
            body.linkPointed(url)
        }
    }

    Component.onDestruction: {
        linkPointed("")
        pageView?.close?.()
    }
}
