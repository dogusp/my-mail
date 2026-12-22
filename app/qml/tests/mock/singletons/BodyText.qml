pragma Singleton

import QtQuick

// The stand-in for the bridge's `BodyText` (ARCHITECTURE §9.5): what styles a plain-text body is C++,
// which the QML tests do not have, so this only remembers what it was asked for. The look itself is
// checked by `tests/body_text.rs`.
QtObject {
    property var calls: []
    property var titles: []

    function styleTitle(document: TextDocument, lineHeight: real) {
        titles = titles.concat([lineHeight])
    }

    function style(document: TextDocument, lineHeight: real, quoteIndent: real, quoteColour: color, linkColour: color, quotes: list<int>, links: list<int>) {
        calls = calls.concat([{ lineHeight: lineHeight, quoteIndent: quoteIndent, quoteColour: quoteColour,
                                linkColour: linkColour, quotes: Array.from(quotes), links: Array.from(links) }])
    }
}
