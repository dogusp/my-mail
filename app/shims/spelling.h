// The marks under misspelt words (docs/ARCHITECTURE.md §9.7). They are kept beside the paragraphs of a
// `TextEdit`'s document, so they are in neither its text nor its undo nor the mail that is sent; what is
// wrong is found out in Rust (crates/spell).
//
// Every function takes a document or null, on Qt's thread. A paragraph is called by a number that stays
// its own while it lives.
#pragma once

#include <QtCore/QList>
#include <QtCore/QString>
#include <QtCore/QStringList>
#include <QtQuick/QQuickTextDocument>

namespace mymail {

// The paragraphs whose words changed since they were checked, and in `paragraphs` their numbers. Links
// are U+FFFC in them, as pictures are; a quoted paragraph is empty.
QStringList uncheckedParagraphs(QQuickTextDocument* document, QList<int>& paragraphs);
// Marks the wrong words of paragraphs that were as `texts` says when they were checked. `wrong` has for
// each how many there are, then their places and lengths. A mark on words that changed since is left out.
void setWrongWords(QQuickTextDocument* document, const QList<int>& paragraphs, const QStringList& texts,
                   const QList<int>& wrong);
// Every paragraph is to be checked again; the marks stay until then.
void checkAgain(QQuickTextDocument* document);
// The lines under the wrong words between `top` and `bottom`: x, y and width of each. The word that
// `typing` is in or at the end of is still being written; -1 for none.
QList<double> wrongWordLines(QQuickTextDocument* document, int typing, double top, double bottom);
// Where the marked word around `position` starts and ends; empty for none.
QList<int> wrongWordAt(QQuickTextDocument* document, int position);
// The text of the paragraph around `position` as it is checked, and where it starts.
QString paragraphAt(QQuickTextDocument* document, int position);
int paragraphStart(QQuickTextDocument* document, int position);
// Puts `word` where another one stood, in that one's format: one step of undo.
void replaceWord(QQuickTextDocument* document, int start, int end, const QString& word);

// The name of a language in English: "Turkish" for `tr_TR`, with its region if that is wanted. Empty for
// one Qt does not know.
QString languageName(const QString& name, bool withRegion);

} // namespace mymail
