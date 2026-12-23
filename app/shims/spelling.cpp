#include "my-mail/shims/spelling.h"

#include <QtCore/QHash>
#include <QtCore/QLocale>
#include <QtGui/QAbstractTextDocumentLayout>
#include <QtGui/QTextBlock>
#include <QtGui/QTextCursor>
#include <QtGui/QTextDocument>
#include <QtGui/QTextLayout>

#include <algorithm>
#include <utility>

namespace mymail {

namespace {

// What is known of a paragraph's words. It goes with the paragraph.
struct Checked final : QTextBlockUserData
{
    explicit Checked(int number)
        : number(number)
    {
    }

    // Takes in what happened to the text since the marks were made: they move with their words, and
    // one whose word was touched is gone.
    void follow(const QString& now)
    {
        if (now == text)
            return;
        const int shorter = std::min(text.size(), now.size());
        int head = 0;
        while (head < shorter && text[head] == now[head])
            ++head;
        int tail = 0;
        while (tail < shorter - head && text[text.size() - 1 - tail] == now[now.size() - 1 - tail])
            ++tail;
        const int moved = now.size() - text.size();
        const int changedEnd = text.size() - tail;
        QList<std::pair<int, int>> kept;
        for (const auto& [start, length] : std::as_const(wrong)) {
            const int end = start + length;
            // A letter right before or after it makes it another word.
            if (end < head || (end == head && !isLetter(now, end)))
                kept.append({ start, length });
            else if (start > changedEnd || (start == changedEnd && !isLetter(now, start + moved - 1)))
                kept.append({ start + moved, length });
        }
        wrong = kept;
        text = now;
        stale = true;
    }

    static bool isLetter(const QString& text, int at)
    {
        return at >= 0 && at < text.size() && (text[at].isLetterOrNumber() || text[at].isSurrogate());
    }

    const int number;
    // The text the marks are in.
    QString text;
    QList<std::pair<int, int>> wrong;
    bool stale = true;
};

QTextDocument* textOf(QQuickTextDocument* document)
{
    return document ? document->textDocument() : nullptr;
}

// A paragraph as it is checked. What is in a link, a picture and somebody else's words are not.
QString wordsOf(const QTextBlock& block)
{
    if (block.blockFormat().intProperty(QTextFormat::BlockQuoteLevel) > 0)
        return {};
    QString words = block.text();
    for (auto it = block.begin(); !it.atEnd(); ++it) {
        const QTextFragment fragment = it.fragment();
        if (!fragment.charFormat().isAnchor())
            continue;
        const int start = fragment.position() - block.position();
        const int end = std::min(start + fragment.length(), int(words.size()));
        for (int at = start; at < end; ++at)
            words[at] = QChar::ObjectReplacementCharacter;
    }
    return words;
}

Checked* known(const QTextBlock& block)
{
    // Nothing else in the application keeps something with a paragraph.
    return static_cast<Checked*>(block.userData());
}

Checked* follow(const QTextBlock& block)
{
    Checked* checked = known(block);
    if (checked)
        checked->follow(wordsOf(block));
    return checked;
}

QTextBlock blockAt(const QTextDocument* text, int position)
{
    return text->findBlock(std::clamp(position, 0, std::max(0, text->characterCount() - 1)));
}

} // namespace

QStringList uncheckedParagraphs(QQuickTextDocument* document, QList<int>& paragraphs)
{
    QStringList texts;
    QTextDocument* text = textOf(document);
    if (!text)
        return texts;
    static int numbers = 0;
    for (QTextBlock block = text->begin(); block.isValid(); block = block.next()) {
        Checked* checked = follow(block);
        if (!checked) {
            checked = new Checked(++numbers);
            block.setUserData(checked);
            checked->follow(wordsOf(block));
        }
        if (!checked->stale)
            continue;
        if (checked->text.isEmpty()) {
            checked->stale = false;
            continue;
        }
        paragraphs.append(checked->number);
        texts.append(checked->text);
    }
    return texts;
}

void setWrongWords(QQuickTextDocument* document, const QList<int>& paragraphs, const QStringList& texts,
                   const QList<int>& wrong)
{
    QTextDocument* text = textOf(document);
    if (!text)
        return;
    struct Found
    {
        QString text;
        QList<std::pair<int, int>> wrong;
    };
    QHash<int, Found> found;
    int at = 0;
    for (int index = 0; index < std::min(paragraphs.size(), texts.size()) && at < wrong.size(); ++index) {
        Found one { texts[index], {} };
        for (int left = wrong[at++]; left > 0 && at + 1 < wrong.size(); --left, at += 2)
            one.wrong.append({ wrong[at], wrong[at + 1] });
        found.insert(paragraphs[index], one);
    }
    for (QTextBlock block = text->begin(); block.isValid(); block = block.next()) {
        Checked* checked = known(block);
        const auto it = checked ? found.constFind(checked->number) : found.constEnd();
        if (it == found.constEnd())
            continue;
        checked->text = it->text;
        checked->wrong = it->wrong;
        checked->stale = false;
        checked->follow(wordsOf(block));
    }
}

void checkAgain(QQuickTextDocument* document)
{
    QTextDocument* text = textOf(document);
    if (!text)
        return;
    for (QTextBlock block = text->begin(); block.isValid(); block = block.next()) {
        if (Checked* checked = known(block))
            checked->stale = true;
    }
}

QList<double> wrongWordLines(QQuickTextDocument* document, int typing, double top, double bottom)
{
    QList<double> lines;
    QTextDocument* text = textOf(document);
    if (!text)
        return lines;
    const QAbstractTextDocumentLayout* layout = text->documentLayout();
    for (QTextBlock block = text->begin(); block.isValid(); block = block.next()) {
        const Checked* before = known(block);
        if (!before || before->wrong.isEmpty())
            continue;
        const QRectF place = layout->blockBoundingRect(block);
        if (place.bottom() < top)
            continue;
        if (place.top() > bottom)
            break;
        const Checked* checked = follow(block);
        for (const auto& [start, length] : checked->wrong) {
            const int at = typing - block.position();
            if (typing >= 0 && at > start && at <= start + length)
                continue;
            // A long word can be broken over two lines.
            for (int from = start; from < start + length;) {
                const QTextLine line = block.layout()->lineForTextPosition(from);
                if (!line.isValid())
                    break;
                const int lineEnd = line.textStart() + line.textLength();
                const int to = std::min(start + length, lineEnd);
                if (to <= from)
                    break;
                const double x1 = line.cursorToX(from);
                const double x2 = line.cursorToX(to);
                lines << block.layout()->position().x() + std::min(x1, x2)
                      << place.top() + line.y() + line.ascent() << std::abs(x2 - x1);
                from = to;
            }
        }
    }
    return lines;
}

QList<int> wrongWordAt(QQuickTextDocument* document, int position)
{
    QTextDocument* text = textOf(document);
    if (!text)
        return {};
    const QTextBlock block = blockAt(text, position);
    const Checked* checked = follow(block);
    if (!checked)
        return {};
    for (const auto& [start, length] : checked->wrong) {
        const int from = block.position() + start;
        if (position >= from && position <= from + length)
            return { from, from + length };
    }
    return {};
}

QString paragraphAt(QQuickTextDocument* document, int position)
{
    const QTextDocument* text = textOf(document);
    return text ? wordsOf(blockAt(text, position)) : QString();
}

int paragraphStart(QQuickTextDocument* document, int position)
{
    const QTextDocument* text = textOf(document);
    return text ? blockAt(text, position).position() : 0;
}

void replaceWord(QQuickTextDocument* document, int start, int end, const QString& word)
{
    QTextDocument* text = textOf(document);
    if (!text || start < 0 || end <= start || end > text->characterCount() - 1)
        return;
    QTextCursor cursor(text);
    cursor.setPosition(start + 1);
    const QTextCharFormat format = cursor.charFormat();
    cursor.setPosition(start);
    cursor.setPosition(end, QTextCursor::KeepAnchor);
    cursor.insertText(word, format);
}

QString languageName(const QString& name, bool withRegion)
{
    // `de_DE_frami`, `ca_ES-valencia`: what follows the region is somebody's edition.
    const QStringList parts = QString(name).replace(u'-', u'_').split(u'_');
    const QLocale::Language language = QLocale::codeToLanguage(parts[0]);
    if (language == QLocale::AnyLanguage || language == QLocale::C)
        return {};
    QString words = QLocale::languageToString(language);
    if (!withRegion)
        return words;
    QStringList more;
    for (qsizetype at = 1; at < parts.size(); ++at) {
        const QLocale::Territory region = QLocale::codeToTerritory(parts[at]);
        more << (region == QLocale::AnyTerritory ? parts[at] : QLocale::territoryToString(region));
    }
    if (!more.isEmpty())
        words += QStringLiteral(" (%1)").arg(more.join(QStringLiteral(", ")));
    return words;
}

} // namespace mymail
