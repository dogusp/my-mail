import QtQml

// A stand-in for the core's `SharedCalendar` in the QML tests: opening a colleague's calendar, step by step.
QtObject {
    id: shared

    property string state
    property bool byKeyboard: true
    property var accounts: ["Work · alex@example.com"]
    property int account: 0
    property string address
    property string problem
    property bool canOpen: address.length > 0
    property string directoryText
    property string permissionText
    property string title
    property string words
    property string personName
    property string personInitials
    property string personAddress
    property string waitingText
    property var actions: []

    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }

    function show(name: string) {
        title = words = personName = personInitials = personAddress = waitingText = problem = ""
        actions = []
        this[name]()
    }
    function form() {
        permissionText = "The first time, Microsoft asks for one more permission in the browser: to read and change calendars that others share with you. "
                         + "my-mail uses it only for those you open here."
        state = "form"
    }
    function waiting() {
        title = "Finish in your browser"
        words = "Microsoft asks there whether my-mail may also use calendars that others share with you. Come back here afterwards."
        waitingText = "Waiting for Microsoft…"
        actions = [{ id: "cancel", text: "Cancel", kind: "secondary" }, { id: "again", text: "Open the page again", kind: "secondary" }]
        state = "waiting"
    }
    function busy() {
        title = "Only when they are busy"
        personName = "Mara Lindqvist"
        personInitials = "ML"
        personAddress = "mara.lindqvist@example.com"
        words = "Mara shares only when they are busy. You would see blocks without titles or places."
        actions = [{ id: "show", text: "Show that", kind: "primary" }, { id: "ask", text: "Ask Mara for more…", kind: "secondary" }]
        state = "busy"
    }
    function refused() {
        title = "That calendar can't be opened"
        words = "Microsoft says no for paul.novak@example.com. Paul hasn't shared the calendar with you, or the address isn't right."
        actions = [{ id: "ask", text: "Ask Paul…", kind: "primary" }, { id: "change", text: "Change the address", kind: "secondary" }]
        state = "refused"
    }

    function setAccount(index: int) {
        record("setAccount " + index)
        account = index
    }
    function setAddress(text: string) {
        address = text
        problem = ""
        directoryText = text.length > 1 ? "Search Example Ltd for “" + text + "”" : ""
    }
    function searchDirectory() { record("searchDirectory") }
    function open() {
        record("open " + address)
        if (address.indexOf("@") < 0)
            problem = "The end is missing: it looks like name@example.com."
        else
            show("waiting")
    }
    function act(id: string) {
        record("act " + id)
        if (id === "change")
            show("form")
        else if (id !== "again")
            state = ""
    }
    function close() {
        record("close")
        state = ""
    }
}
