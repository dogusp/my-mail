import QtQuick
import MyMail

// A Label for text that others wrote (a name, a subject): its lines are as high as the style says
// for our own fonts, and grow for a script whose letters come from a taller font of the system
// (Arabic, Devanagari, Thai…), instead of running into what is above and below.
Label {
    id: control

    lineHeightMode: Text.ProportionalHeight
    lineHeight: metrics.height > 0 ? styleLineHeight / metrics.height : 1

    FontMetrics {
        id: metrics

        font: control.font
    }
}
