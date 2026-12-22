// The look of a plain-text message body (docs/ARCHITECTURE.md §9.5): line height, quote indents and
// link colours are formats of the text's document, which QML cannot reach.
#pragma once

#include <QtCore/QList>
#include <QtGui/QColor>
#include <QtQuick/QQuickTextDocument>

namespace mymail {

// Gives the text of `document` its formats, replacing those it had; the text itself, and what is
// selected in it, do not change. Every line is `lineHeight` high, each paragraph reads in the
// direction of its own words, `quotes` (start, length, depth, start, …) are indented by
// `quoteIndent` for each level and drawn in `quoteColour`, `links` (start, length, start, …) are
// underlined and drawn in `linkColour`. Positions are UTF-16 units; a range outside the text is
// cut to it.
void styleBody(QQuickTextDocument* document, double lineHeight, double quoteIndent,
               const QColor& quoteColour, const QColor& linkColour, const QList<int>& quotes,
               const QList<int>& links);

// Gives a title its lines: at least `lineHeight` high, higher for letters that need it (another
// script's font), and on the left whatever the direction of the words.
void styleTitle(QQuickTextDocument* document, double lineHeight);

} // namespace mymail
