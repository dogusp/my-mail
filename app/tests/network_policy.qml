import QtQuick

// Run by network_policy.rs in an engine secured like the application's, loaded from memory under
// a `qrc:` address. Every request below must fail without a connection and without a file being
// read; the application's own resource must load. Exits with 0 when all of that holds, otherwise
// with a bit per failed check (see `verdict`). @PORT@ and @DIR@ are filled in by the test.
Item {
    id: root

    property var xhrStatus: ({})
    readonly property var xhrUrls: [
        "http://127.0.0.1:@PORT@/beacon",
        "https://127.0.0.1:@PORT@/beacon"
    ]
    readonly property var images: [httpImage, httpsImage, fileImage, dataImage, ownImage]
    readonly property var fonts: [httpFont, fileFont]
    readonly property var loaders: [httpLoader, fileLoader]
    readonly property bool settled: Object.keys(xhrStatus).length === xhrUrls.length
        && images.every(image => image.status !== Image.Loading && image.status !== Image.Null)
        && fonts.every(font => font.status !== FontLoader.Loading)
        && loaders.every(loader => loader.status !== Loader.Loading)

    function verdict() {
        let code = 0
        if (httpImage.status !== Image.Error) code |= 1
        if (httpsImage.status !== Image.Error) code |= 2
        if (fileImage.status !== Image.Error) code |= 4
        if (dataImage.status !== Image.Error) code |= 8
        if (fonts.some(font => font.status !== FontLoader.Error)) code |= 16
        if (loaders.some(loader => loader.status !== Loader.Error)) code |= 32
        if (xhrUrls.some(url => xhrStatus[url] !== 0)) code |= 64
        if (ownImage.status !== Image.Ready) code |= 128
        return code
    }

    // The text's images have no status of their own: give them a moment after everything else.
    onSettledChanged: if (settled) finish.start()

    Timer {
        id: finish

        interval: 500
        onTriggered: Qt.exit(root.verdict())
    }

    Image { id: httpImage; source: "http://127.0.0.1:@PORT@/remote.png" }
    Image { id: httpsImage; source: "https://127.0.0.1:@PORT@/remote.png" }
    Image { id: fileImage; source: "file://@DIR@/image.png" }
    Image {
        id: dataImage

        source: "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>"
    }
    // The application's own resource still loads.
    Image { id: ownImage; source: "qrc:/qt/qml/MyMail/resources/icons/mail.svg" }

    FontLoader { id: httpFont; source: "http://127.0.0.1:@PORT@/font.ttf" }
    FontLoader { id: fileFont; source: "file://@DIR@/font.ttf" }

    Loader { id: httpLoader; source: "http://127.0.0.1:@PORT@/remote.qml" }
    Loader { id: fileLoader; source: "file://@DIR@/loader.qml" }

    // Markup that asks for images, as a message might. Shown as our text is (plain), it loads
    // nothing at all.
    Text {
        textFormat: Text.PlainText
        text: "<img src=\"http://127.0.0.1:@PORT@/text.png\"><img src=\"file://@DIR@/text.png\">"
    }

    // Rich text asks Qt's text image loader, which takes an absolute `file:` URL without asking
    // the URL interceptor; that is why no text of ours may be rich (app/tests/qml.rs). Its
    // network requests are still refused: this one must make no connection.
    Text {
        textFormat: Text.RichText
        text: "<img src=\"http://127.0.0.1:@PORT@/rich.png\">"
    }

    Component.onCompleted: {
        // Qt itself refuses `file:` requests (QML_XHR_ALLOW_FILE_READ is off) and never finishes
        // them; the test only checks that the file is not opened.
        const fileRequest = new XMLHttpRequest()
        fileRequest.open("GET", "file://@DIR@/request.json")
        fileRequest.send()

        for (const url of xhrUrls) {
            const request = new XMLHttpRequest()
            request.onreadystatechange = () => {
                if (request.readyState === XMLHttpRequest.DONE) {
                    const status = Object.assign({}, root.xhrStatus)
                    status[url] = request.status
                    root.xhrStatus = status
                }
            }
            try {
                request.open("GET", url)
                request.send()
            } catch (error) {
                const status = Object.assign({}, root.xhrStatus)
                status[url] = 0
                root.xhrStatus = status
            }
        }
    }

    Timer {
        interval: 10000
        running: true
        onTriggered: {
            console.info("unsettled: xhr " + JSON.stringify(root.xhrStatus)
                         + " images " + root.images.map(image => image.status)
                         + " fonts " + root.fonts.map(font => font.status)
                         + " loaders " + root.loaders.map(loader => loader.status))
            Qt.exit(255)
        }
    }
}
