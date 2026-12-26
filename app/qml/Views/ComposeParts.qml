import QtQml

// The core's objects of one mail being written (ARCHITECTURE §9.7), as the writing views take them.
QtObject {
    required property var draft
    required property var to
    required property var cc
    required property var bcc
    required property var suggestions
    required property var files
    // What is said over the text (§9.13); null where nothing is.
    property var notes: null
    // Whether it is encrypted, and what is said about that (§9.13); null where nothing is.
    property var protection: null
    // Who is in the chip of a group (§9.7).
    required property var chipPeople
}
