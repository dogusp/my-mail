#include "body_text.h"

#include <QtGui/QTextBlock>
#include <QtGui/QTextCursor>
#include <QtGui/QTextDocument>

#include <algorithm>

namespace mymail {

namespace {

// A cursor over `length` characters from `start`, cut to the text; without a selection when nothing
// is left.
QTextCursor range(QTextDocument* text, int start, int length)
{
    const int end = std::max(0, text->characterCount() - 1);
    const int from = std::clamp(start, 0, end);
    QTextCursor cursor(text);
    cursor.setPosition(from);
    cursor.setPosition(from + std::clamp(length, 0, end - from), QTextCursor::KeepAnchor);
    return cursor;
}

} // namespace

void styleBody(QQuickTextDocument* document, double lineHeight, double quoteIndent,
               const QColor& quoteColour, const QColor& linkColour, const QList<int>& quotes,
               const QList<int>& links)
{
    QTextDocument* text = document ? document->textDocument() : nullptr;
    if (!text)
        return;

    QTextCursor all(text);
    all.beginEditBlock();
    all.select(QTextCursor::Document);
    all.setCharFormat(QTextCharFormat());
    for (QTextBlock block = text->begin(); block.isValid(); block = block.next()) {
        QTextBlockFormat format;
        format.setLineHeight(lineHeight, QTextBlockFormat::FixedHeight);
        format.setLayoutDirection(block.text().isRightToLeft() ? Qt::RightToLeft : Qt::LeftToRight);
        // Left is the side the paragraph starts at, whichever that is.
        format.setAlignment(Qt::AlignLeft);
        QTextCursor(block).setBlockFormat(format);
    }

    for (qsizetype at = 0; at + 2 < quotes.size(); at += 3) {
        QTextCursor quote = range(text, quotes[at], quotes[at + 1]);
        QTextBlockFormat indented;
        indented.setLeftMargin(quoteIndent * std::max(0, quotes[at + 2]));
        quote.mergeBlockFormat(indented);
        QTextCharFormat muted;
        muted.setForeground(quoteColour);
        quote.mergeCharFormat(muted);
    }
    for (qsizetype at = 0; at + 1 < links.size(); at += 2) {
        QTextCharFormat link;
        link.setForeground(linkColour);
        link.setFontUnderline(true);
        range(text, links[at], links[at + 1]).mergeCharFormat(link);
    }
    all.endEditBlock();
}

void styleTitle(QQuickTextDocument* document, double lineHeight)
{
    QTextDocument* text = document ? document->textDocument() : nullptr;
    if (!text)
        return;

    QTextBlockFormat format;
    format.setLineHeight(lineHeight, QTextBlockFormat::MinimumHeight);
    format.setAlignment(Qt::AlignLeft | Qt::AlignAbsolute);
    QTextCursor all(text);
    all.select(QTextCursor::Document);
    all.setBlockFormat(format);
}

} // namespace mymail
