import QtQml

// A stand-in for the core's `Writing` (ARCHITECTURE §9.7): Settings → Writing in the QML tests.
QtObject {
    id: writing

    property list<string> signatureNames: ["Work", "Short"]
    property int current: 0
    property string html: "Mara Lindqvist<br>Platform · Example Works"
    property string textMissing
    property list<string> accountTitles: ["Work · you@work.example.com", "Personal · you@example.org"]
    property list<int> newChoices: [0, -1]
    property list<int> replyChoices: [1, -1]
    property list<string> undoTimes: ["Off", "5 s", "10 s", "20 s", "30 s"]
    property int undoTime: 2

    property var calls: []

    signal contentReplaced()
    signal pictureReady(string name, var bytes, bool place)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open() {
        record("open")
    }

    function select(index: int) {
        record("select " + index)
        current = index
        html = signatureNames[index]
        contentReplaced()
    }

    function add() {
        record("add")
        signatureNames = signatureNames.concat(["New signature"])
        current = signatureNames.length - 1
        html = ""
        contentReplaced()
    }

    function removeCurrent() {
        record("removeCurrent")
        signatureNames = signatureNames.filter((name, at) => at !== current)
        current = Math.min(current, signatureNames.length - 1)
        contentReplaced()
    }

    function rename(name: string) {
        record("rename " + name)
        signatureNames = signatureNames.map((old, at) => at === current ? name : old)
    }

    function pastedInPart() {
        record("pastedInPart")
    }

    function setHtml(text: string) {
        record("setHtml " + text)
    }

    function choose(account: int, replies: bool, signature: int) {
        record("choose " + account + " " + replies + " " + signature)
        const list = Array.from(replies ? replyChoices : newChoices)
        list[account] = signature
        if (replies)
            replyChoices = list
        else
            newChoices = list
    }

    function setUndoTime(index: int) {
        record("setUndoTime " + index)
        undoTime = index
    }

    function choosePicture() {
        record("choosePicture")
    }

    function takeClipboard(primary: bool) {
        record("takeClipboard " + primary)
    }
}
