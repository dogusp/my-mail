import QtQml

// A stand-in for the core's `EventWords` (ARCHITECTURE §9.14) in the QML tests: the description of an event, with what the view of a mail's
// text asks a `Draft` for. An event has no signature and no quote.
QtObject {
    id: words

    property string formId
    property string bodyHtml
    readonly property string signatureHtml: ""
    readonly property string quoteHtml: ""
    property bool held: false
    readonly property bool hasSignature: false
    readonly property bool hasQuote: false
    readonly property bool quoteShown: false
    readonly property string quoteIntro: ""
    readonly property string quoteMissing: ""
    property var calls: []

    signal contentReplaced(string part)
    signal contentWanted()
    signal mentionFound(string words)
    signal pictureReady(string name, var bytes, bool place)

    function record(call: string) { calls = calls.concat([call]) }
    function edited(part: string) { record("edited " + part) }
    function pastedInPart(part: string) { record("pastedInPart " + part) }
    function setContent(body: string, signature: string, quote: string) { record("setContent " + body) }
    function setQuoteShown(shown: bool) { record("setQuoteShown " + shown) }
    function takeClipboard(primary: bool) { record("takeClipboard " + primary) }
    function attachPicture(name: string) { record("attachPicture " + name) }
    function openLink(target: string) { record("openLink " + target) }
}
