import QtQml

// A stand-in for the core's `Settings` object (ARCHITECTURE §9.2) in the QML tests. It offers
// every section of the drawing so the navigation's keys can be tested; the core offers only
// the sections that are built.
QtObject {
    property list<string> sections: ["Accounts", "Appearance", "Mail", "Writing", "Automatic replies", "Notifications",
                                       "Keyboard", "About"]
    property int section: 0
    property var calls: []

    function showSection(index: int) {
        calls = calls.concat(["showSection " + index])
        if (index >= 0 && index < sections.length)
            section = index
    }
}
