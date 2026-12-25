pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "What it can't do" (DESIGN §3.41), in plain words before the first key.
KeyStep {
    id: step

    firstItem: go

    KeyLimitLines {
        width: parent ? parent.width : 0
    }

    buttons: [
        Button {
            id: go

            objectName: "keyContinue"
            variant: Button.Primary
            text: "Continue"
            onClicked: step.keys.goOn()
        },
        Button {
            objectName: "keyCancel"
            text: "Cancel"
            onClicked: step.cancelled()
        }
    ]
}
