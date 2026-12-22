import QtQuick
import QtWebEngine
import MyMail

// The engine of a MailBodyView: Qt WebEngine showing the one page its `body` names, with everything
// else it could do refused (ARCHITECTURE §7.2). It is loaded with the first HTML message, since
// importing QtWebEngine starts work of its own, and it is not used on its own.
WebEngineView {
    id: engine

    required property MailBody body
    // What the page is enlarged by.
    required property real wantedZoom

    signal pageLoaded()
    // The answer to `body.look`.
    signal looked(bool drawn)
    signal linkClicked(string url)
    signal linkHoveredOver(string url)
    signal menuRequested(point position, string url, string selection)

    // Set by Rust once every setting is; nothing is loaded before.
    property bool locked: false

    // The process that shows the page forgets it when it ends.
    function restoreZoom() {
        zoomFactor = Qt.binding(() => engine.wantedZoom)
    }

    activeFocusOnTab: true
    focus: true
    zoomFactor: wantedZoom
    url: Qt.url(locked ? body.address : "about:blank")

    Component.onCompleted: locked = body.lock(engine)

    // Our own page, once. A click on a link is told, and goes nowhere.
    onNavigationRequested: (request) => {
        const url = request.url.toString()
        if (request.isMainFrame && request.navigationType !== WebEngineNavigationRequest.LinkClickedNavigation
                && body.mayOpen(url)) {
            request.accept()
            return
        }
        request.reject()
        if (request.isMainFrame && request.navigationType === WebEngineNavigationRequest.LinkClickedNavigation)
            engine.linkClicked(url)
    }
    // target="_blank", and a click with the middle button or with Ctrl.
    onNewWindowRequested: (request) => {
        if (request.userInitiated)
            engine.linkClicked(request.requestedUrl.toString())
    }
    onLinkHovered: (url) => engine.linkHoveredOver(url.toString())

    onLoadingChanged: (info) => {
        if (info.status === WebEngineView.LoadSucceededStatus) {
            body.loaded(info.url.toString(), true)
            if (info.url.toString() === body.address)
                engine.pageLoaded()
        } else if (info.status === WebEngineView.LoadFailedStatus) {
            body.loaded(info.url.toString(), false)
        }
    }
    // A page without a title has its address for one, and no two loads share theirs: the new one is
    // here.
    onTitleChanged: {
        restoreZoom()
        body.arrived()
    }
    onRenderProcessTerminated: body.crashed()

    // The engine's own menus, bubbles and dialogs never show: they are no part of my-mail, and what
    // they offer (save, view source, choose a file) is none of a message's business.
    onContextMenuRequested: (request) => {
        request.accepted = true
        engine.menuRequested(request.position, request.linkUrl.toString(), request.selectedText)
    }
    onTooltipRequested: (request) => request.accepted = true
    onTouchSelectionMenuRequested: (request) => request.accepted = true
    onJavaScriptDialogRequested: (request) => {
        request.accepted = true
        request.dialogReject()
    }
    onColorDialogRequested: (request) => {
        request.accepted = true
        request.dialogReject()
    }
    onFileDialogRequested: (request) => {
        request.accepted = true
        request.dialogReject()
    }
    onAuthenticationDialogRequested: (request) => {
        request.accepted = true
        request.dialogReject()
    }
    onPermissionRequested: (permission) => permission.deny()
    onFullScreenRequested: (request) => request.reject()
    onCertificateError: (error) => error.rejectCertificate()
    // Qt would write it to the log, and it can quote the message.
    onJavaScriptConsoleMessage: {}
}
