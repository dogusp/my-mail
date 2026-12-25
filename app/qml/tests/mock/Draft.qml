import QtQml

// A stand-in for the core's `Draft` (ARCHITECTURE §9.7), one message being written, in the QML tests.
// The words are the approved boards'. What the view asks for is recorded in `calls` and, where the
// core would answer at once, answered.
QtObject {
    id: draft

    property string draftId: "1"
    property string kind: "new"
    property string subject
    property list<string> accountNames: ["Work · Microsoft 365", "Personal · Outlook.com", "Studio · Microsoft 365"]
    property list<string> accountAddresses: ["you@work.example.com", "you@example.org", "studio@example.com"]
    property int account: 0
    property list<string> signatureNames: ["Work", "Short"]
    property int signature: 0
    property bool ccShown: false
    property bool bccShown: false
    property bool hasSignature: true
    property bool hasQuote: false
    property bool quoteShown: false
    property string quoteIntro
    property string textMissing
    property string quoteMissing
    property string bodyHtml
    property string signatureHtml: "Mara Lindqvist<br>Platform · Example Works"
    property string quoteHtml
    property bool held: false
    property string saveState
    property string saveText
    property string saveShort
    property string problemField
    property string problemText
    property string askKind
    property string askText
    property string askAction
    property string closeQuestion
    property bool closable: true

    property var calls: []

    signal contentReplaced(string part)
    signal contentWanted()
    signal settleWanted()
    signal mentionFound(string words)
    signal pictureReady(string name, var bytes, bool place)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setSubject(text: string) {
        subject = text
    }

    function setAccount(index: int) {
        record("setAccount " + index)
        account = index
    }

    function setSignature(index: int) {
        record("setSignature " + index)
        signature = index
        hasSignature = index >= 0
    }

    function showField(field: string) {
        record("showField " + field)
        if (field === "cc")
            ccShown = true
        else
            bccShown = true
    }

    function setQuoteShown(shown: bool) {
        record("setQuoteShown " + shown)
        quoteShown = shown
    }

    function edited(part: string) {
        record("edited " + part)
    }

    function pastedInPart(part: string) {
        record("pastedInPart " + part)
    }

    function setContent(body: string, signature: string, quote: string) {
        record("setContent " + body)
    }

    function attachFiles() {
        record("attachFiles")
    }

    function attachUrls(urls: list<string>, inText: bool) {
        record("attachUrls " + urls.length + " " + inText)
    }

    function takeClipboard(primary: bool) {
        record("takeClipboard " + primary)
    }

    function choosePicture() {
        record("choosePicture")
    }

    function attachPicture(name: string) {
        record("attachPicture " + name)
    }

    function openLink(target: string) {
        record("openLink " + target)
    }

    function answerAsk(anyway: bool) {
        record("answerAsk " + anyway)
        askKind = ""
    }

    function send() {
        record("send")
    }

    function save() {
        record("save")
    }

    function discard() {
        record("discard")
    }

    function popOut() {
        record("popOut")
    }

    function close() {
        record("close")
        if (!closable)
            closeQuestion = "The disk is full and Microsoft can't be reached, so closing now loses the text."
    }

    function answerClose(lose: bool) {
        record("answerClose " + lose)
        closeQuestion = ""
    }
}
