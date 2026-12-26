import QtQml

// A stand-in for the core's `Toasts` object (ARCHITECTURE §9.2) in the QML tests: the toast
// showing now, one at a time. `show` plays the core raising one; it is not part of the contract.
QtObject {
    property string message
    property string actionText
    property string secondActionText
    property bool error: false
    property bool undoable: false
    property string kind
    property string spoken
    property bool held: false
    property bool showing: false
    property int serial: 0
    property var calls: []
    // It is the toast of a change that counts down: its second button goes alone.
    property bool countsOn: false
    property var onAct: null

    function record(call: string) {
        calls = calls.concat([call])
    }

    function show(text: string, action: string, isError: bool, isUndo: bool, act: var) {
        message = text
        actionText = action
        secondActionText = ""
        error = isError
        undoable = isUndo
        onAct = act === undefined ? null : act
        serial = serial + 1
        showing = true
    }

    function act() {
        record("act")
        const run = onAct
        showing = false
        onAct = null
        if (run)
            run()
    }
    function actSecond() {
        record("actSecond")
        if (countsOn) {
            secondActionText = ""
            return
        }
        showing = false
        onAct = null
    }
    function dismiss() {
        record("dismiss")
        showing = false
        onAct = null
    }
    function expire() {
        record("expire")
        showing = false
        onAct = null
    }
}
