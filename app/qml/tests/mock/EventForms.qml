import QtQml.Models

// A stand-in for the core's `EventForms` (ARCHITECTURE §9.14) in the QML tests: a row for every event that is being written.
ListModel {
    id: model

    signal raiseRequested(string formId)
}
