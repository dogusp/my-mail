// The text of a mail being written (docs/ARCHITECTURE.md §9.7): what the editor's buttons do to the
// document behind a rich-text `TextEdit`. QML and Rust reach neither a document's formats, lists and
// pictures nor the clipboard's HTML. What is done and when is decided by the caller; HTML that comes
// in here has been through Rust.
//
// Every function takes a document or null, and positions in UTF-16 units; positions outside the
// text are cut to it. Everything but `loadText` is one step of the document's undo.
#pragma once

#include <QtCore/QByteArray>
#include <QtCore/QList>
#include <QtCore/QString>
#include <QtCore/QStringList>
#include <QtGui/QColor>
#include <QtQuick/QQuickTextDocument>

namespace mymail {

// How the text looks, which is no part of it: links in `linkColour`, underlined; marked words
// underlined in `markColour`.
void setEditorLook(QQuickTextDocument* document, const QColor& linkColour, const QColor& markColour,
                   const QList<QColor>& inks, const QList<QColor>& shown);
// Marks the first place where `words` stand as whole words, and nothing else; none for no words. The
// mark moves with the text and is gone when its words change.
void markText(QQuickTextDocument* document, const QString& words);

// Replaces the whole text by `html`; it cannot be undone. Lines are at least `lineHeight` high and a
// quote is `quoteIndent` from its bar.
void loadText(QQuickTextDocument* document, const QString& html, double lineHeight, double quoteIndent);
// The text as HTML, for Rust to read: quotes have the margins `<blockquote>` has.
QString textHtml(QQuickTextDocument* document, int start, int end);

// A number that is another one after each edit, undo and redo included, and stays while the text is only
// laid out or highlighted again. Qt's `textChanged` comes for those too.
int textRevision(QQuickTextDocument* document);

// What the characters from `start` to `end` all are, or, when these are the same, what typing there
// gives: `bold`, `italic`, `underline`, `bulleted`, `numbered`, `quote`.
QStringList textStates(QQuickTextDocument* document, int start, int end);
// Their colour as `#rrggbb`; empty for none of its own, `mixed` for several.
QString textColour(QQuickTextDocument* document, int start, int end);
// Gives them one of the states above or takes it away. With nothing selected, `bold`, `italic` and
// `underline` are for what is typed next.
void setTextState(QQuickTextDocument* document, int start, int end, const QString& state, bool on);
// An invalid colour is none.
void setTextColour(QQuickTextDocument* document, int start, int end, const QColor& colour);
// Text without a format of its own, in ordinary paragraphs. Links, lists and quotes stay.
void clearTextFormat(QQuickTextDocument* document, int start, int end);
// The cursor went to `position`: what was chosen for typing somewhere else is over.
void cursorMoved(QQuickTextDocument* document, int position);
// `Enter` in an empty item of a list or an empty line of a quote ends it. False when `position` is in
// neither, and nothing was done.
bool endEmptyLine(QQuickTextDocument* document, int position);

// Types `text` at `position` when it is to look other than what is before it: a format was chosen for it,
// or a link ends there. One step of undo. False when it is typing as usual, and nothing was done.
bool typeText(QQuickTextDocument* document, int position, const QString& text);

// Puts `html` or, when it is null, `text` in place of what is between `start` and `end`.
void insertText(QQuickTextDocument* document, int start, int end, const QString& html,
                const QString& text);

// The link around `position`: its first character, the one after its last, or nothing.
QList<int> linkRange(QQuickTextDocument* document, int position);
QString linkTarget(QQuickTextDocument* document, int position);
void setLink(QQuickTextDocument* document, int start, int end, const QString& text,
             const QString& target);
void removeLink(QQuickTextDocument* document, int position);

// Pictures. `name` is what the text calls the picture by. False when `bytes` are no picture Qt reads.
bool addPicture(QQuickTextDocument* document, const QString& name, const QByteArray& bytes);
bool hasPicture(QQuickTextDocument* document, const QString& name);
void insertPicture(QQuickTextDocument* document, int position, const QString& name, int width);
// The picture at `position` or just before it, -1 for none.
int pictureAt(QQuickTextDocument* document, int position);
QString pictureName(QQuickTextDocument* document, int at);
// Its width and height as shown, then its own.
QList<int> pictureSize(QQuickTextDocument* document, int at);
void setPictureWidth(QQuickTextDocument* document, int at, int width);
QString pictureDescription(QQuickTextDocument* document, int at);
void setPictureDescription(QQuickTextDocument* document, int at, const QString& description);

// The quoted parts, for their bars: top, height and level (from 1) of each run of lines.
QList<int> quoteBars(QQuickTextDocument* document);

// The clipboard, or the primary selection (what a middle click pastes).
QString clipboardHtml(bool primary);
QString clipboardText(bool primary);
// What our own editor put there, as its HTML.
QString clipboardOwn(bool primary);
bool clipboardHasPicture(bool primary);
// The picture on it, as a PNG, JPEG, GIF or WebP file; empty without one.
QByteArray clipboardPicture(bool primary);
// The files on it, as local paths; empty when anything on it is no local file.
QStringList clipboardFiles(bool primary);
void setClipboard(const QString& html, const QString& text, const QString& own);

} // namespace mymail
