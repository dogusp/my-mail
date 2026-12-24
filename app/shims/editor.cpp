#include "my-mail/shims/editor.h"

#include <QtCore/QBuffer>
#include <QtCore/QHash>
#include <QtCore/QMimeData>
#include <QtCore/QUrl>
#include <QtGui/QAbstractTextDocumentLayout>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QImage>
#include <QtGui/QImageReader>
#include <QtGui/QSyntaxHighlighter>
#include <QtGui/QTextBlock>
#include <QtGui/QTextCursor>
#include <QtGui/QTextDocument>
#include <QtGui/QTextDocumentFragment>
#include <QtGui/QTextList>

#include <algorithm>
#include <memory>
#include <optional>

namespace mymail {

namespace {

// The margins `QTextDocument` gives a `<blockquote>`, on both sides; what `Fragment::from_editor`
// (crates/compose) takes for a quote.
constexpr int QuoteMargin = 40;

const QString OwnFormat = QStringLiteral("application/x-my-mail-text");

int lastPosition(const QTextDocument* text)
{
    return std::max(0, text->characterCount() - 1);
}

// A cursor from `start` to `end`, both cut to the text.
QTextCursor range(QTextDocument* text, int start, int end)
{
    const int last = lastPosition(text);
    const int from = std::clamp(std::min(start, end), 0, last);
    const int to = std::clamp(std::max(start, end), 0, last);
    QTextCursor cursor(text);
    cursor.setPosition(from);
    cursor.setPosition(to, QTextCursor::KeepAnchor);
    return cursor;
}

// The paragraphs a range touches. A range that ends where a paragraph starts does not touch it.
QList<QTextBlock> blocksOf(const QTextCursor& cursor)
{
    QList<QTextBlock> blocks;
    const int end = cursor.selectionEnd();
    for (QTextBlock block = cursor.document()->findBlock(cursor.selectionStart()); block.isValid();
         block = block.next()) {
        if (!blocks.isEmpty() && block.position() >= end)
            break;
        blocks.append(block);
    }
    return blocks;
}

int quoteLevel(const QTextBlock& block)
{
    return block.blockFormat().intProperty(QTextFormat::BlockQuoteLevel);
}

bool isBulleted(const QTextList* list)
{
    return list && list->format().style() <= QTextListFormat::ListDisc
        && list->format().style() >= QTextListFormat::ListSquare;
}

bool isNumbered(const QTextList* list)
{
    return list && list->format().style() < QTextListFormat::ListSquare;
}

// The format of the character at `position`.
QTextCharFormat formatOf(QTextDocument* text, int position)
{
    QTextCursor cursor(text);
    cursor.setPosition(std::clamp(position + 1, 0, lastPosition(text)));
    return cursor.charFormat();
}

// What the editor keeps for one document, for as long as that lives. It highlights links, so their
// look is no part of the text (nor of its undo), and gives what is typed the format chosen for it.
class Editor final : public QSyntaxHighlighter
{
public:
    static Editor* of(QQuickTextDocument* document)
    {
        QTextDocument* text = document ? document->textDocument() : nullptr;
        if (!text)
            return nullptr;
        static QHash<QTextDocument*, Editor*> editors;
        if (Editor* known = editors.value(text))
            return known;
        auto* editor = new Editor(text);
        editors.insert(text, editor);
        QObject::connect(editor, &QObject::destroyed, [text] { editors.remove(text); });
        return editor;
    }

    explicit Editor(QTextDocument* text)
        : QSyntaxHighlighter(static_cast<QObject*>(text))
        , text(text)
    {
        setDocument(text);
        text->setIndentWidth(ListIndent);
        connect(text, &QTextDocument::contentsChange, this, &Editor::noteChange);
        connect(text, &QTextDocument::contentsChanged, this, &Editor::finishChange);
        text->setResourceProvider([this](const QUrl& url) { return pictures.value(url.toString()); });
    }

    // Makes a change of our own: one step of undo, which is not taken for typing.
    template <typename Change>
    void change(const Change& apply)
    {
        const bool outer = std::exchange(busy, true);
        QTextCursor step(text);
        step.beginEditBlock();
        apply();
        step.endEditBlock();
        busy = outer;
        typed.reset();
    }

    // Shows links, shades and the mark as they are now. The text stays as it is: Qt makes this a revision and a
    // change of the whole text, which it is not.
    void repaint()
    {
        const int before = text->revision();
        shownRevision = revision();
        rehighlight();
        shownRevision.reset();
        repaints += text->revision() - before;
    }

    // Another number after every change of the text, and only then.
    int revision() const { return shownRevision.value_or(text->revision() - repaints); }

    // The format typing at `position` gives.
    QTextCharFormat typingFormat(int position) const
    {
        if (chosen && chosenAt == position)
            return *chosen;
        QTextCursor cursor(text);
        const int at = std::clamp(position, 0, lastPosition(text));
        cursor.setPosition(at);
        QTextCharFormat format = cursor.charFormat();
        // Not what a picture is, and a link ends where it ends.
        format.clearProperty(QTextFormat::ObjectType);
        if (format.isAnchor() && (at == lastPosition(text) || formatOf(text, at).anchorHref() != format.anchorHref())) {
            format.clearProperty(QTextFormat::IsAnchor);
            format.clearProperty(QTextFormat::AnchorHref);
        }
        return format;
    }

    void choose(int position, const QTextCharFormat& format)
    {
        chosen = format;
        chosenAt = position;
    }

    // Elsewhere what was chosen for typing is over; while something typed is being put in, the cursor
    // moves first and the format is still wanted.
    void cursorAt(int position)
    {
        if (chosenAt != position && !typed)
            chosen.reset();
    }

    // The look of the paragraphs of a range that came in as HTML: our line height, and quotes with
    // their level and our margin.
    void settle(int start, int end)
    {
        const QTextCursor cursor = range(text, start, end);
        for (const QTextBlock& block : blocksOf(cursor)) {
            QTextBlockFormat format = block.blockFormat();
            format.setLineHeight(lineHeight, QTextBlockFormat::MinimumHeight);
            const int level = std::max(quoteLevel(block),
                                       int(std::min(format.leftMargin(), format.rightMargin())) / QuoteMargin);
            setQuoteLevel(format, level);
            setDirection(format, block);
            QTextCursor(block).setBlockFormat(format);
        }
        // A link looks as the theme says, not as Qt's HTML reader does.
        for (const auto& [from, to] : runs(cursor, [](const QTextCharFormat& f) { return f.isAnchor(); })) {
            QTextCursor link = range(text, from, to);
            for (const auto& [a, b] : runs(link, [](const QTextCharFormat&) { return true; })) {
                QTextCursor part = range(text, a, b);
                QTextCharFormat format = formatOf(text, a);
                format.clearForeground();
                format.clearProperty(QTextFormat::TextUnderlineStyle);
                format.clearProperty(QTextFormat::FontUnderline);
                part.setCharFormat(format);
            }
        }
    }

    void setQuoteLevel(QTextBlockFormat& format, int level) const
    {
        if (level > 0) {
            format.setProperty(QTextFormat::BlockQuoteLevel, level);
            format.setLeftMargin(level * quoteIndent);
        } else {
            if (format.hasProperty(QTextFormat::BlockQuoteLevel))
                format.setLeftMargin(0);
            format.clearProperty(QTextFormat::BlockQuoteLevel);
        }
        format.setRightMargin(0);
    }

    // The parts of `cursor`'s selection whose characters `wanted` accepts, one for each run of a
    // format.
    template <typename Wanted>
    static QList<std::pair<int, int>> runs(const QTextCursor& cursor, const Wanted& wanted)
    {
        QList<std::pair<int, int>> found;
        const int start = cursor.selectionStart();
        const int end = cursor.selectionEnd();
        for (const QTextBlock& block : blocksOf(cursor)) {
            for (auto it = block.begin(); !it.atEnd(); ++it) {
                const QTextFragment fragment = it.fragment();
                const int from = std::max(start, fragment.position());
                const int to = std::min(end, fragment.position() + fragment.length());
                if (from < to && wanted(fragment.charFormat()))
                    found.append({ from, to });
            }
        }
        return found;
    }

    QTextDocument* const text;
    double lineHeight = 0;
    double quoteIndent = 0;
    QColor linkColour;
    QColor markColour;
    // A colour of text as it is sent, and the shade it is shown in on this theme.
    QHash<QRgb, QColor> shades;
    int markStart = 0;
    int markLength = 0;
    QHash<QString, QImage> pictures;
    std::optional<QTextCharFormat> chosen;
    int chosenAt = -1;

protected:
    void highlightBlock(const QString& line) override
    {
        const QTextBlock block = currentBlock();
        for (auto it = block.begin(); !it.atEnd(); ++it) {
            const QTextFragment fragment = it.fragment();
            if (!fragment.charFormat().isAnchor()) {
                if (!fragment.charFormat().hasProperty(QTextFormat::ForegroundBrush))
                    continue;
                const auto shade = shades.constFind(fragment.charFormat().foreground().color().rgb());
                if (shade == shades.cend())
                    continue;
                QTextCharFormat shown;
                shown.setForeground(*shade);
                setFormat(fragment.position() - block.position(), fragment.length(), shown);
                continue;
            }
            QTextCharFormat format;
            format.setForeground(linkColour);
            format.setFontUnderline(true);
            setFormat(fragment.position() - block.position(), fragment.length(), format);
        }
        const int from = std::max(0, markStart - block.position());
        const int to = std::min(int(line.size()), markStart + markLength - block.position());
        for (int at = from; at < to; ++at) {
            QTextCharFormat marked = format(at);
            marked.setUnderlineStyle(QTextCharFormat::SingleUnderline);
            marked.setUnderlineColor(markColour);
            setFormat(at, 1, marked);
        }
    }

private:
    // Only `repaint` may.
    using QSyntaxHighlighter::rehighlight;
    using QSyntaxHighlighter::rehighlightBlock;

    static constexpr int ListIndent = 22;

    // A paragraph reads in the direction of its own words, and says so to whoever gets the mail. Both
    // directions are set: without one Qt Quick gives a paragraph that of the whole text. While it has no
    // letters it keeps the one it has, which is that of the paragraph it was begun from.
    static void setDirection(QTextBlockFormat& format, const QTextBlock& block)
    {
        const QString line = block.text();
        const bool letters = std::any_of(line.cbegin(), line.cend(), [](QChar c) {
            return c.direction() == QChar::DirL || c.direction() == QChar::DirR || c.direction() == QChar::DirAL;
        });
        if (letters)
            format.setLayoutDirection(line.isRightToLeft() ? Qt::RightToLeft : Qt::LeftToRight);
        // The side it begins at, which is the right one in a right-to-left paragraph. HTML leaves
        // it out.
        if (!format.hasProperty(QTextFormat::BlockAlignment))
            format.setAlignment(Qt::AlignLeft);
    }

    void noteChange(int position, int removed, int added)
    {
        if (shownRevision)
            return;
        // The marked words move with the text; words that change are marked no more.
        if (position + removed <= markStart)
            markStart += added - removed;
        else if (position < markStart + markLength)
            markLength = 0;

        // What undo and redo bring back is complete as it is; only after them is there a redo.
        if (busy || text->isRedoAvailable() || added == 0)
            return;
        typed = Typed { position, removed, added };
    }

    void finishChange()
    {
        if (shownRevision)
            return;
        const std::optional<Typed> change = std::exchange(typed, std::nullopt);
        if (busy || !change)
            return;
        busy = true;
        const int start = change->position;
        const int end = std::min(start + change->added, lastPosition(text));
        QTextCursor step(text);
        bool joined = false;
        const auto join = [&] {
            if (!joined)
                step.joinPreviousEditBlock();
            joined = true;
        };
        if (chosen && chosenAt >= start && chosenAt < end) {
            join();
            range(text, chosenAt, end).setCharFormat(*chosen);
        } else if (change->removed == 0 && start < end) {
            // Typed right after a link, it is not part of it.
            const QString target = formatOf(text, start).anchorHref();
            const bool goesOn = end < lastPosition(text) && formatOf(text, end).anchorHref() == target;
            if (!target.isEmpty() && !goesOn) {
                QTextCharFormat format = formatOf(text, start);
                format.clearProperty(QTextFormat::IsAnchor);
                format.clearProperty(QTextFormat::AnchorHref);
                join();
                range(text, start, end).setCharFormat(format);
            }
        }
        chosen.reset();
        for (const QTextBlock& block : blocksOf(range(text, start, end))) {
            QTextBlockFormat format = block.blockFormat();
            setDirection(format, block);
            if (format != block.blockFormat()) {
                join();
                QTextCursor(block).setBlockFormat(format);
            }
        }
        if (joined)
            step.endEditBlock();
        busy = false;
    }

    struct Typed {
        int position;
        int removed;
        int added;
    };
    std::optional<Typed> typed;
    bool busy = false;
    // The text's revisions that were repaints, and its own one while it is repainted.
    int repaints = 0;
    std::optional<int> shownRevision;
};

QTextList* listBefore(const QTextBlock& block, bool numbered)
{
    QTextList* list = block.previous().isValid() ? block.previous().textList() : nullptr;
    return (numbered ? isNumbered(list) : isBulleted(list)) ? list : nullptr;
}

void leaveList(const QTextBlock& block)
{
    if (QTextList* list = block.textList()) {
        list->remove(block);
        QTextBlockFormat format = block.blockFormat();
        format.setIndent(0);
        QTextCursor(block).setBlockFormat(format);
    }
}

const QMimeData* clipboard(bool primary)
{
    QClipboard* clipboard = QGuiApplication::clipboard();
    if (primary && !clipboard->supportsSelection())
        return nullptr;
    return clipboard->mimeData(primary ? QClipboard::Selection : QClipboard::Clipboard);
}

QTextImageFormat pictureFormat(Editor* editor, int at)
{
    // (A `QTextImageFormat` of its own making would be valid.)
    if (!editor || at < 0 || at >= lastPosition(editor->text))
        return QTextCharFormat().toImageFormat();
    return formatOf(editor->text, at).toImageFormat();
}

template <typename Apply>
void changePicture(QQuickTextDocument* document, int at, const Apply& apply)
{
    Editor* editor = Editor::of(document);
    QTextImageFormat format = pictureFormat(editor, at);
    if (!format.isValid())
        return;
    apply(*editor, format);
    editor->change([&] { range(editor->text, at, at + 1).setCharFormat(format); });
}

} // namespace

void setEditorLook(QQuickTextDocument* document, const QColor& linkColour, const QColor& markColour,
                   const QList<QColor>& inks, const QList<QColor>& shown)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    editor->linkColour = linkColour;
    editor->markColour = markColour;
    editor->shades.clear();
    for (qsizetype at = 0; at < std::min(inks.size(), shown.size()); ++at)
        editor->shades.insert(inks.at(at).rgb(), shown.at(at));
    editor->repaint();
}

void markText(QQuickTextDocument* document, const QString& words)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    const QTextCursor found = words.isEmpty() ? QTextCursor()
                                              : editor->text->find(words, 0, QTextDocument::FindWholeWords);
    editor->markStart = found.isNull() ? 0 : found.selectionStart();
    editor->markLength = found.isNull() ? 0 : found.selectionEnd() - found.selectionStart();
    editor->repaint();
}

void loadText(QQuickTextDocument* document, const QString& html, double lineHeight, double quoteIndent)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    editor->lineHeight = lineHeight;
    editor->quoteIndent = quoteIndent;
    editor->chosen.reset();
    editor->change([&] { editor->text->setHtml(html); });
    editor->change([&] { editor->settle(0, lastPosition(editor->text)); });
    editor->text->clearUndoRedoStacks();
}

int textRevision(QQuickTextDocument* document)
{
    const Editor* editor = Editor::of(document);
    return editor ? editor->revision() : 0;
}

QString textHtml(QQuickTextDocument* document, int start, int end)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return {};
    const std::unique_ptr<QTextDocument> copy(new QTextDocument);
    copy->setDefaultFont(editor->text->defaultFont());
    copy->setUndoRedoEnabled(false);
    const QTextCursor part = range(editor->text, start, end);
    QTextCursor(copy.get()).insertFragment(QTextDocumentFragment(part));
    // A fragment leaves the format of its first paragraph out when it does not hold all of it.
    if (part.selectionEnd() == lastPosition(editor->text) || blocksOf(part).size() > 1) {
        const QTextBlock first = editor->text->findBlock(part.selectionStart());
        if (!first.textList())
            QTextCursor(copy.get()).setBlockFormat(first.blockFormat());
    }
    for (QTextBlock block = copy->begin(); block.isValid(); block = block.next()) {
        if (const int level = quoteLevel(block)) {
            QTextBlockFormat format = block.blockFormat();
            format.setLeftMargin(level * QuoteMargin);
            format.setRightMargin(level * QuoteMargin);
            QTextCursor(block).setBlockFormat(format);
        }
    }
    return copy->toHtml();
}

QStringList textStates(QQuickTextDocument* document, int start, int end)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return {};
    const QTextCursor cursor = range(editor->text, start, end);
    bool bold = true;
    bool italic = true;
    bool underline = true;
    const auto count = [&](const QTextCharFormat& format) {
        bold = bold && format.fontWeight() >= QFont::DemiBold;
        italic = italic && format.fontItalic();
        underline = underline && format.fontUnderline();
    };
    const auto parts = Editor::runs(cursor, [](const QTextCharFormat& f) { return !f.isImageFormat(); });
    for (const auto& [from, to] : parts)
        count(formatOf(editor->text, from));
    if (parts.isEmpty())
        count(editor->typingFormat(cursor.selectionStart()));
    bool bulleted = true;
    bool numbered = true;
    bool quote = true;
    for (const QTextBlock& block : blocksOf(cursor)) {
        bulleted = bulleted && isBulleted(block.textList());
        numbered = numbered && isNumbered(block.textList());
        quote = quote && quoteLevel(block) > 0;
    }
    QStringList states;
    const std::initializer_list<std::pair<bool, const char*>> all = {
        { bold, "bold" }, { italic, "italic" }, { underline, "underline" },
        { bulleted, "bulleted" }, { numbered, "numbered" }, { quote, "quote" },
    };
    for (const auto& [on, name] : all) {
        if (on)
            states.append(QLatin1String(name));
    }
    return states;
}

QString textColour(QQuickTextDocument* document, int start, int end)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return {};
    const auto name = [](const QTextCharFormat& format) {
        return format.hasProperty(QTextFormat::ForegroundBrush) ? format.foreground().color().name() : QString();
    };
    const QTextCursor cursor = range(editor->text, start, end);
    const auto parts = Editor::runs(cursor, [](const QTextCharFormat& f) { return !f.isImageFormat(); });
    if (parts.isEmpty())
        return name(editor->typingFormat(cursor.selectionStart()));
    const QString colour = name(formatOf(editor->text, parts.first().first));
    for (const auto& [from, to] : parts) {
        if (name(formatOf(editor->text, from)) != colour)
            return QStringLiteral("mixed");
    }
    return colour;
}

void setTextState(QQuickTextDocument* document, int start, int end, const QString& state, bool on)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    QTextCursor cursor = range(editor->text, start, end);
    const auto put = [&](QTextCharFormat& format) {
        if (state == QLatin1String("bold"))
            format.setFontWeight(on ? QFont::Bold : QFont::Normal);
        else if (state == QLatin1String("italic"))
            format.setFontItalic(on);
        else
            format.setFontUnderline(on);
    };
    if (state == QLatin1String("quote")) {
        editor->change([&] {
            for (const QTextBlock& block : blocksOf(cursor)) {
                QTextBlockFormat format = block.blockFormat();
                editor->setQuoteLevel(format, on ? std::max(1, quoteLevel(block)) : 0);
                QTextCursor(block).setBlockFormat(format);
            }
        });
    } else if (state == QLatin1String("bulleted") || state == QLatin1String("numbered")) {
        const bool numbered = state == QLatin1String("numbered");
        editor->change([&] {
            const QList<QTextBlock> blocks = blocksOf(cursor);
            for (const QTextBlock& block : blocks)
                leaveList(block);
            if (!on)
                return;
            // The items of a list like it right above go on.
            QTextList* list = listBefore(blocks.first(), numbered);
            for (const QTextBlock& block : blocks) {
                if (list) {
                    list->add(block);
                } else {
                    QTextListFormat format;
                    format.setStyle(numbered ? QTextListFormat::ListDecimal : QTextListFormat::ListDisc);
                    list = QTextCursor(block).createList(format);
                }
            }
        });
    } else if (cursor.hasSelection()) {
        QTextCharFormat format;
        put(format);
        editor->change([&] { cursor.mergeCharFormat(format); });
    } else {
        QTextCharFormat format = editor->typingFormat(cursor.position());
        put(format);
        editor->choose(cursor.position(), format);
    }
}

void setTextColour(QQuickTextDocument* document, int start, int end, const QColor& colour)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    const QTextCursor cursor = range(editor->text, start, end);
    const auto put = [&](QTextCharFormat& format) {
        if (colour.isValid())
            format.setForeground(colour);
        else
            format.clearForeground();
    };
    if (!cursor.hasSelection()) {
        QTextCharFormat format = editor->typingFormat(cursor.position());
        put(format);
        editor->choose(cursor.position(), format);
        return;
    }
    editor->change([&] {
        for (const auto& [from, to] : Editor::runs(cursor, [](const QTextCharFormat& f) { return !f.isImageFormat(); })) {
            QTextCharFormat format = formatOf(editor->text, from);
            put(format);
            range(editor->text, from, to).setCharFormat(format);
        }
    });
}

void clearTextFormat(QQuickTextDocument* document, int start, int end)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    const QTextCursor cursor = range(editor->text, start, end);
    if (!cursor.hasSelection()) {
        editor->choose(cursor.position(), QTextCharFormat());
        return;
    }
    editor->change([&] {
        for (const auto& [from, to] : Editor::runs(cursor, [](const QTextCharFormat& f) { return !f.isImageFormat(); })) {
            QTextCharFormat plain;
            const QTextCharFormat had = formatOf(editor->text, from);
            if (had.isAnchor()) {
                plain.setAnchor(true);
                plain.setAnchorHref(had.anchorHref());
            }
            range(editor->text, from, to).setCharFormat(plain);
        }
        for (const QTextBlock& block : blocksOf(cursor)) {
            QTextBlockFormat format = block.blockFormat();
            format.clearProperty(QTextFormat::HeadingLevel);
            format.setAlignment(Qt::AlignLeft);
            format.clearBackground();
            QTextCursor(block).setBlockFormat(format);
        }
    });
}

void cursorMoved(QQuickTextDocument* document, int position)
{
    Editor* editor = Editor::of(document);
    if (editor)
        editor->cursorAt(position);
}

bool endEmptyLine(QQuickTextDocument* document, int position)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return false;
    const QTextBlock block = editor->text->findBlock(std::clamp(position, 0, lastPosition(editor->text)));
    if (block.length() > 1 || (!block.textList() && quoteLevel(block) == 0))
        return false;
    editor->change([&] {
        if (block.textList()) {
            leaveList(block);
        } else {
            QTextBlockFormat format = block.blockFormat();
            editor->setQuoteLevel(format, quoteLevel(block) - 1);
            QTextCursor(block).setBlockFormat(format);
        }
    });
    return true;
}

bool typeText(QQuickTextDocument* document, int position, const QString& text)
{
    Editor* editor = Editor::of(document);
    if (!editor || text.isEmpty())
        return false;
    QTextCursor cursor = range(editor->text, position, position);
    const QTextCharFormat format = editor->typingFormat(position);
    if (format == cursor.charFormat())
        return false;
    editor->change([&] {
        cursor.insertText(text, format);
        editor->settle(cursor.position() - int(text.size()), cursor.position());
    });
    editor->chosen.reset();
    return true;
}

void insertText(QQuickTextDocument* document, int start, int end, const QString& html, const QString& text)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    QTextCursor cursor = range(editor->text, start, end);
    const int from = cursor.selectionStart();
    const QTextCharFormat typing = editor->typingFormat(from);
    editor->change([&] {
        cursor.removeSelectedText();
        if (html.isNull()) {
            cursor.insertText(text, typing);
        } else {
            cursor.insertFragment(QTextDocumentFragment::fromHtml(html));
        }
        editor->settle(from, cursor.position());
    });
    editor->chosen.reset();
}

QList<int> linkRange(QQuickTextDocument* document, int position)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return {};
    QTextDocument* text = editor->text;
    const QTextBlock block = text->findBlock(std::clamp(position, 0, lastPosition(text)));
    const auto target = [&](int at) {
        return at >= block.position() && at < block.position() + block.length() - 1 ? formatOf(text, at).anchorHref()
                                                                                    : QString();
    };
    // The one the cursor is in, else the one it is right after.
    int at = std::clamp(position, 0, lastPosition(text));
    if (target(at).isEmpty())
        --at;
    const QString link = target(at);
    if (link.isEmpty())
        return {};
    int first = at;
    while (target(first - 1) == link)
        --first;
    int last = at + 1;
    while (target(last) == link)
        ++last;
    return { first, last };
}

QString linkTarget(QQuickTextDocument* document, int position)
{
    const QList<int> link = linkRange(document, position);
    return link.isEmpty() ? QString() : formatOf(document->textDocument(), link.first()).anchorHref();
}

void setLink(QQuickTextDocument* document, int start, int end, const QString& text, const QString& target)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return;
    QTextCursor cursor = range(editor->text, start, end);
    const int from = cursor.selectionStart();
    editor->change([&] {
        // The same words keep their own formats.
        QString selected = cursor.selectedText();
        selected.replace(QChar::ParagraphSeparator, QLatin1Char(' '));
        if (selected != text || !cursor.hasSelection()) {
            QTextCharFormat format = editor->typingFormat(from);
            cursor.insertText(text, format);
            cursor = range(editor->text, from, cursor.position());
        }
        QTextCharFormat link;
        link.setAnchor(true);
        link.setAnchorHref(target);
        cursor.mergeCharFormat(link);
    });
}

void removeLink(QQuickTextDocument* document, int position)
{
    const QList<int> link = linkRange(document, position);
    if (link.isEmpty())
        return;
    Editor* editor = Editor::of(document);
    const QTextCursor cursor = range(editor->text, link.first(), link.last());
    editor->change([&] {
        for (const auto& [from, to] : Editor::runs(cursor, [](const QTextCharFormat&) { return true; })) {
            QTextCharFormat format = formatOf(editor->text, from);
            format.clearProperty(QTextFormat::IsAnchor);
            format.clearProperty(QTextFormat::AnchorHref);
            range(editor->text, from, to).setCharFormat(format);
        }
    });
}

bool addPicture(QQuickTextDocument* document, const QString& name, const QByteArray& bytes)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return false;
    QBuffer buffer;
    buffer.setData(bytes);
    buffer.open(QIODevice::ReadOnly);
    QImageReader reader(&buffer);
    reader.setAutoTransform(true);
    const QImage picture = reader.read();
    if (picture.isNull())
        return false;
    editor->pictures.insert(QUrl(name).toString(), picture);
    editor->text->addResource(QTextDocument::ImageResource, QUrl(name), picture);
    // Shown where the text already has it.
    editor->text->markContentsDirty(0, editor->text->characterCount());
    return true;
}

bool hasPicture(QQuickTextDocument* document, const QString& name)
{
    const Editor* editor = Editor::of(document);
    return editor && editor->pictures.contains(QUrl(name).toString());
}

void insertPicture(QQuickTextDocument* document, int position, const QString& name, int width)
{
    Editor* editor = Editor::of(document);
    const QImage picture = editor ? editor->pictures.value(QUrl(name).toString()) : QImage();
    if (picture.isNull())
        return;
    QTextImageFormat format;
    format.setName(name);
    const int shown = std::clamp(width, 1, picture.width());
    format.setWidth(shown);
    format.setHeight(std::max(1, picture.height() * shown / picture.width()));
    editor->change([&] { range(editor->text, position, position).insertImage(format); });
}

int pictureAt(QQuickTextDocument* document, int position)
{
    Editor* editor = Editor::of(document);
    for (const int at : { position, position - 1 }) {
        if (pictureFormat(editor, at).isValid())
            return at;
    }
    return -1;
}

QString pictureName(QQuickTextDocument* document, int at)
{
    return pictureFormat(Editor::of(document), at).name();
}

QList<int> pictureSize(QQuickTextDocument* document, int at)
{
    Editor* editor = Editor::of(document);
    const QTextImageFormat format = pictureFormat(editor, at);
    if (!format.isValid())
        return {};
    const QImage picture = editor->pictures.value(QUrl(format.name()).toString());
    const int width = format.width() > 0 ? int(format.width()) : picture.width();
    const int height = format.height() > 0 ? int(format.height())
        : picture.width() > 0              ? picture.height() * width / picture.width()
                                           : 0;
    return { width, height, picture.width(), picture.height() };
}

void setPictureWidth(QQuickTextDocument* document, int at, int width)
{
    changePicture(document, at, [&](const Editor& editor, QTextImageFormat& format) {
        const QImage picture = editor.pictures.value(QUrl(format.name()).toString());
        const double ratio = picture.isNull() ? (format.width() > 0 ? format.height() / format.width() : 1)
                                              : double(picture.height()) / picture.width();
        format.setWidth(std::max(1, width));
        format.setHeight(std::max(1, qRound(std::max(1, width) * ratio)));
    });
}

QString pictureDescription(QQuickTextDocument* document, int at)
{
    return pictureFormat(Editor::of(document), at).stringProperty(QTextFormat::ImageAltText);
}

void setPictureDescription(QQuickTextDocument* document, int at, const QString& description)
{
    changePicture(document, at, [&](const Editor&, QTextImageFormat& format) {
        format.setProperty(QTextFormat::ImageAltText, description);
    });
}

QList<int> quoteBars(QQuickTextDocument* document)
{
    Editor* editor = Editor::of(document);
    if (!editor)
        return {};
    QList<int> bars;
    const QAbstractTextDocumentLayout* layout = editor->text->documentLayout();
    int before = 0;
    for (QTextBlock block = editor->text->begin(); block.isValid(); block = block.next()) {
        const int level = quoteLevel(block);
        if (level > 0) {
            const QRectF place = layout->blockBoundingRect(block);
            // Not the rectangle's own bottom: it leaves out what the line height adds.
            const QTextLine last = block.layout()->lineAt(block.layout()->lineCount() - 1);
            const double height = last.isValid() ? last.y() + last.height() : place.height();
            const int bottom = qRound(place.top() + height);
            if (level == before) {
                bars[bars.size() - 2] = bottom - bars[bars.size() - 3];
            } else {
                const int top = qRound(place.top());
                bars << top << bottom - top << level;
            }
        }
        before = level;
    }
    return bars;
}

QString clipboardHtml(bool primary)
{
    const QMimeData* data = clipboard(primary);
    return data && data->hasHtml() ? data->html() : QString();
}

QString clipboardText(bool primary)
{
    const QMimeData* data = clipboard(primary);
    return data && data->hasText() ? data->text() : QString();
}

QString clipboardOwn(bool primary)
{
    const QMimeData* data = clipboard(primary);
    return data ? QString::fromUtf8(data->data(OwnFormat)) : QString();
}

bool clipboardHasPicture(bool primary)
{
    const QMimeData* data = clipboard(primary);
    return data && data->hasImage();
}

QByteArray clipboardPicture(bool primary)
{
    const QMimeData* data = clipboard(primary);
    if (!data)
        return {};
    // As the other application has it: what is made of it again here may be larger or worse.
    for (const char* format : {"image/png", "image/jpeg", "image/gif", "image/webp"}) {
        QByteArray bytes = data->data(QString::fromLatin1(format));
        if (!bytes.isEmpty())
            return bytes;
    }
    const QImage image = qvariant_cast<QImage>(data->imageData());
    if (image.isNull())
        return {};
    QByteArray bytes;
    QBuffer buffer(&bytes);
    buffer.open(QIODevice::WriteOnly);
    if (!image.save(&buffer, "PNG"))
        return {};
    return bytes;
}

QStringList clipboardFiles(bool primary)
{
    const QMimeData* data = clipboard(primary);
    QStringList files;
    if (!data || !data->hasUrls())
        return files;
    for (const QUrl& url : data->urls()) {
        if (!url.isLocalFile())
            return {};
        files.append(url.toLocalFile());
    }
    return files;
}

void setClipboard(const QString& html, const QString& text, const QString& own)
{
    auto* data = new QMimeData;
    if (!html.isEmpty())
        data->setHtml(html);
    data->setText(text);
    if (!own.isEmpty())
        data->setData(OwnFormat, own.toUtf8());
    QGuiApplication::clipboard()->setMimeData(data);
}

} // namespace mymail
