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
    // `{ lead, before, who, after, text, take, leave, remove }` and `[{ title, people: [{ name, address }] }]`
    property var hiddenBar
    property var hiddenPeople
    property bool closable: true

    property var calls: []

    signal contentReplaced(string part)
    signal contentWanted()
    signal settleWanted()
    signal mentionFound(string words)
    signal askWanted()
    signal hiddenWanted()
    signal hiddenPeopleWanted()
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

    // The server is known not to take an address; `askWanted` comes once Send was pressed.
    function askAboutAddress(address: string, letter: string) {
        askText = `The mail server can't send to ${address}: it doesn't take the letter “${letter}” in an address.`
        askAction = "Remove the address"
        askKind = "address"
    }

    // A file with people in its Bcc; `stopped` once Send was pressed.
    function askAboutHidden(stopped: bool, signed: bool) {
        hiddenBar = {
            lead: stopped ? "Not sent yet." : "",
            before: stopped ? "offer.eml still names" : "offer.eml names",
            who: "2 people",
            after: "in Bcc.",
            text: signed ? "It is signed, so they can't be taken out without breaking the signature."
                : stopped ? "" : "Whoever gets this mail could read their addresses.",
            take: signed ? "" : stopped ? "Take them out and send" : "Take them out",
            leave: stopped ? "Send as it is" : "Leave them in",
            remove: signed ? "Remove the file" : ""
        }
        if (stopped)
            hiddenWanted()
    }

    function actOnHidden(act: string) {
        record("actOnHidden " + act)
        if (act === "show") {
            hiddenPeople = [{ title: "In the Bcc of offer.eml",
                              people: [{ name: "Ben Ito", address: "ben@example.org" }, { name: "di@example.org", address: "" }] }]
            hiddenPeopleWanted()
        } else {
            hiddenBar = { lead: "", before: "", who: "", after: "", text: "", take: "", leave: "", remove: "" }
        }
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
