import QtQuick
import MyMail

// The field for a passphrase or a password of a key (DESIGN §3.39 to §3.41). **Nothing typed stays in it for longer than what it was
// typed for**: `purpose` is another value when it was used, and for another file, key or dialog, and then the field is empty and
// hidden again. Every such field is one of these; none empties itself in a way of its own.
TextField {
    id: field

    // Whatever changes when what was typed has done its duty (`KeyPage.piece`).
    required property var purpose

    // The user typed. It isn't told when the field empties itself.
    signal typed()

    property bool emptying: false

    secret: true
    onTextChanged: if (!emptying) typed()
    onPurposeChanged: {
        emptying = true
        text = ""
        emptying = false
        conceal()
    }
}
