//! `Editor`: the QML singleton behind the rich-text editor (ARCHITECTURE §9.7), through the C++ shim
//! (`app/shims/editor.cpp`). QML gives it the `textDocument` of a `TextEdit` and where the cursor
//! is; it holds nothing itself. What comes from the clipboard is decided and cleaned in
//! [`paste`](super::paste), and link addresses are checked by `my-mail-compose`.

use cxx_qt_lib::{CaseSensitivity, QByteArray, QColor, QString, QStringList};
use my_mail_compose::link_target;

use super::long_words;
use super::paste::{self, Clipboard, Paste};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qbytearray.h");
        /// Qt's bytes.
        type QByteArray = cxx_qt_lib::QByteArray;

        include!("cxx-qt-lib/qcolor.h");
        /// Qt's colour type.
        type QColor = cxx_qt_lib::QColor;

        include!("cxx-qt-lib/qstring.h");
        /// Qt's text.
        type QString = cxx_qt_lib::QString;

        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of texts.
        type QStringList = cxx_qt_lib::QStringList;

        include!("cxx-qt-lib/core/qlist/qlist_i32.h");
        /// Qt's list of integers.
        type QList_i32 = cxx_qt_lib::QList<i32>;

        include!("cxx-qt-lib/core/qlist/qlist_QColor.h");
        /// Qt's list of colours.
        type QList_QColor = cxx_qt_lib::QList<cxx_qt_lib::QColor>;

        include!(<QtQuick/QQuickTextDocument>);
        /// The document behind a QML `TextEdit`.
        type QQuickTextDocument;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/editor.h");

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setEditorLook"]
        unsafe fn set_editor_look(
            document: *mut QQuickTextDocument,
            link_colour: &QColor,
            mark_colour: &QColor,
            inks: &QList_QColor,
            shown: &QList_QColor,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "markText"]
        unsafe fn mark_text(document: *mut QQuickTextDocument, words: &QString);

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "loadText"]
        unsafe fn load_text(
            document: *mut QQuickTextDocument,
            html: &QString,
            line_height: f64,
            quote_indent: f64,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "textRevision"]
        unsafe fn text_revision(document: *mut QQuickTextDocument) -> i32;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "textHtml"]
        unsafe fn text_html(document: *mut QQuickTextDocument, start: i32, end: i32) -> QString;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "textStates"]
        unsafe fn text_states(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
        ) -> QStringList;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "textColour"]
        unsafe fn text_colour(document: *mut QQuickTextDocument, start: i32, end: i32) -> QString;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setTextState"]
        unsafe fn set_text_state(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            state: &QString,
            on: bool,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setTextColour"]
        unsafe fn set_text_colour(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            colour: &QColor,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "clearTextFormat"]
        unsafe fn clear_text_format(document: *mut QQuickTextDocument, start: i32, end: i32);

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "cursorMoved"]
        unsafe fn cursor_moved_in(document: *mut QQuickTextDocument, position: i32);

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "endEmptyLine"]
        unsafe fn end_empty_line_in(document: *mut QQuickTextDocument, position: i32) -> bool;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "typeText"]
        unsafe fn type_text_in(
            document: *mut QQuickTextDocument,
            position: i32,
            text: &QString,
        ) -> bool;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "insertText"]
        unsafe fn insert_text(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            html: &QString,
            text: &QString,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "linkRange"]
        unsafe fn link_range_at(document: *mut QQuickTextDocument, position: i32) -> QList_i32;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "linkTarget"]
        unsafe fn link_target_at(document: *mut QQuickTextDocument, position: i32) -> QString;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setLink"]
        unsafe fn set_text_link(
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            text: &QString,
            target: &QString,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "removeLink"]
        unsafe fn remove_text_link(document: *mut QQuickTextDocument, position: i32);

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "addPicture"]
        unsafe fn add_text_picture(
            document: *mut QQuickTextDocument,
            name: &QString,
            bytes: &QByteArray,
        ) -> bool;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "hasPicture"]
        unsafe fn has_picture(document: *mut QQuickTextDocument, name: &QString) -> bool;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "insertPicture"]
        unsafe fn insert_text_picture(
            document: *mut QQuickTextDocument,
            position: i32,
            name: &QString,
            width: i32,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "pictureAt"]
        unsafe fn picture_position(document: *mut QQuickTextDocument, position: i32) -> i32;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "pictureName"]
        unsafe fn picture_name_at(document: *mut QQuickTextDocument, at: i32) -> QString;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "pictureSize"]
        unsafe fn picture_size_at(document: *mut QQuickTextDocument, at: i32) -> QList_i32;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setPictureWidth"]
        unsafe fn set_picture_width_at(document: *mut QQuickTextDocument, at: i32, width: i32);

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "pictureDescription"]
        unsafe fn picture_description_at(document: *mut QQuickTextDocument, at: i32) -> QString;

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "setPictureDescription"]
        unsafe fn set_picture_description_at(
            document: *mut QQuickTextDocument,
            at: i32,
            description: &QString,
        );

        /// See `app/shims/editor.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "quoteBars"]
        unsafe fn quote_bars_of(document: *mut QQuickTextDocument) -> QList_i32;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardHtml"]
        fn clipboard_html(primary: bool) -> QString;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardText"]
        fn clipboard_text(primary: bool) -> QString;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardOwn"]
        fn clipboard_own(primary: bool) -> QString;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardHasPicture"]
        fn clipboard_has_picture(primary: bool) -> bool;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardPicture"]
        fn clipboard_picture_file(primary: bool) -> QByteArray;

        /// See `app/shims/editor.h`.
        #[cxx_name = "clipboardFiles"]
        fn clipboard_files(primary: bool) -> QStringList;

        /// See `app/shims/editor.h`.
        #[cxx_name = "setClipboard"]
        fn set_clipboard(html: &QString, text: &QString, own: &QString);
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type Editor = super::EditorRust;

        /// Whether the clipboard has anything a text takes, or with `plain` words.
        #[qinvokable]
        fn can_paste(self: &Editor, plain: bool) -> bool;

        /// How the text looks, which is no part of it: the colour of its links, of the line under marked words, and
        /// the shade each colour of text (`inks`) is `shown` in, which the text itself does not carry.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn look(
            self: &Editor,
            document: *mut QQuickTextDocument,
            link_colour: &QColor,
            mark_colour: &QColor,
            inks: &QList_QColor,
            shown: &QList_QColor,
        );

        /// Marks the first place where `words` stand as whole words, and nothing else; empty for none.
        /// The mark moves with the text and goes when its words change.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn mark(self: &Editor, document: *mut QQuickTextDocument, words: &QString);

        /// Replaces the whole text, without undo. `html` is what the core gives a view for its editor, never what somebody else wrote.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn load(
            self: &Editor,
            document: *mut QQuickTextDocument,
            html: &QString,
            line_height: f64,
            quote_indent: f64,
        );

        /// The text for `Draft.setContent`.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn html(self: &Editor, document: *mut QQuickTextDocument) -> QString;

        /// Another number after each edit, undo and redo included; the same while the text is only laid out again.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn revision(self: &Editor, document: *mut QQuickTextDocument) -> i32;

        /// What everything from `start` to `end` is, or what typing there gives: `bold`, `italic`, `underline`, `bulleted`, `numbered`, `quote`.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn states(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
        ) -> QStringList;

        /// Its colour as `#rrggbb`, empty for none of its own, `mixed` for several.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn colour(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
        ) -> QString;

        /// Gives all of it one of the states, or takes it away when all of it has it.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn toggle(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            state: &QString,
        );

        /// Colours it; a transparent colour takes its colour away.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn set_colour(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            colour: &QColor,
        );

        /// Leaves only the words and their links, lists and quotes.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn clear_format(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
        );

        /// The cursor went to `position`: what was chosen for typing elsewhere is over.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn cursor_moved(self: &Editor, document: *mut QQuickTextDocument, position: i32);

        /// `Enter` in an empty item of a list or line of a quote ends it; false when there is none.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn end_empty_line(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> bool;

        /// Types `text` where it is to look other than what is before it (a format was chosen, a link
        /// ends); false when Qt can type it as it is.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        #[cxx_name = "typeText"]
        unsafe fn type_text(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
            text: &QString,
        ) -> bool;

        /// Pastes the clipboard (or the primary selection) in place of what is selected. `text` when that was done; `picture` or `files` when it holds those, for the draft to take; empty for nothing.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn paste(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            primary: bool,
            plain: bool,
        ) -> QString;

        /// Copies as a message would have it.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn copy(self: &Editor, document: *mut QQuickTextDocument, start: i32, end: i32);

        /// Where the link around `position` goes; empty for no link.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn link_at(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> QString;

        /// That link's first position and the one after its last.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn link_range(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> QList_i32;

        /// Makes what is selected a link with these words; false when `address` is none a message may carry.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn set_link(
            self: &Editor,
            document: *mut QQuickTextDocument,
            start: i32,
            end: i32,
            text: &QString,
            address: &QString,
        ) -> bool;

        /// Leaves only the words of the link around `position`.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn remove_link(self: &Editor, document: *mut QQuickTextDocument, position: i32);

        /// Gives the text the picture it calls `name`; false when it cannot be shown.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn add_picture(
            self: &Editor,
            document: *mut QQuickTextDocument,
            name: &QString,
            bytes: &QByteArray,
        ) -> bool;

        /// Puts a picture the text was given at `position`, at most as wide as `width`.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn insert_picture(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
            name: &QString,
            width: i32,
        );

        /// The picture at or just before `position`; -1 for none.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn picture_at(
            self: &Editor,
            document: *mut QQuickTextDocument,
            position: i32,
        ) -> i32;

        /// What the text calls the picture at `at`.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn picture_name(
            self: &Editor,
            document: *mut QQuickTextDocument,
            at: i32,
        ) -> QString;

        /// Its width and height, then its own.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn picture_size(
            self: &Editor,
            document: *mut QQuickTextDocument,
            at: i32,
        ) -> QList_i32;

        /// Its height follows.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn set_picture_width(
            self: &Editor,
            document: *mut QQuickTextDocument,
            at: i32,
            width: i32,
        );

        /// What says it in words.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn picture_description(
            self: &Editor,
            document: *mut QQuickTextDocument,
            at: i32,
        ) -> QString;

        /// Says it in words, for those who do not see it.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn set_picture_description(
            self: &Editor,
            document: *mut QQuickTextDocument,
            at: i32,
            description: &QString,
        );

        /// Top, height and level of each quoted part.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn quote_bars(self: &Editor, document: *mut QQuickTextDocument) -> QList_i32;

        /// The web address on the clipboard, to offer for a new link; empty for none.
        #[qinvokable]
        fn offered_link(self: &Editor) -> QString;

        /// A link's address as it is shown.
        #[qinvokable]
        fn shown_link(self: &Editor, target: &QString) -> QString;

        /// Puts a link's address on the clipboard.
        #[qinvokable]
        fn copy_link(self: &Editor, target: &QString);
    }
}

/// The Rust side of `Editor`, which has no state.
#[derive(Default)]
pub struct EditorRust;

// SAFETY of the calls below: the pointer comes from QML, which calls on Qt's thread and gives a
// document that is alive during the call, or null, which the shim checks.
/// The local files on the clipboard, or on the primary selection.
pub(crate) fn files_on_clipboard(primary: bool) -> Vec<std::path::PathBuf> {
    qobject::clipboard_files(primary)
        .iter()
        .map(|path| path.to_string().into())
        .collect()
}

/// The picture on it, as a file has it.
pub(crate) fn clipboard_picture(primary: bool) -> Option<Vec<u8>> {
    let bytes = qobject::clipboard_picture_file(primary);
    (!bytes.is_empty()).then(|| bytes.as_slice().to_vec())
}

/// What a document or the clipboard holds, without the places that are ours.
fn joined(text: &QString) -> String {
    long_words::join(&text.to_string()).into_owned()
}

impl qobject::Editor {
    fn can_paste(&self, plain: bool) -> bool {
        let words = !qobject::clipboard_text(false).is_empty();
        words
            || !plain
                && (!qobject::clipboard_html(false).is_empty()
                    || qobject::clipboard_has_picture(false)
                    || !qobject::clipboard_files(false).is_empty())
    }

    unsafe fn look(
        &self,
        document: *mut qobject::QQuickTextDocument,
        link_colour: &QColor,
        mark_colour: &QColor,
        inks: &qobject::QList_QColor,
        shown: &qobject::QList_QColor,
    ) {
        // SAFETY: as above.
        unsafe { qobject::set_editor_look(document, link_colour, mark_colour, inks, shown) }
    }

    unsafe fn mark(&self, document: *mut qobject::QQuickTextDocument, words: &QString) {
        // SAFETY: as above.
        unsafe { qobject::mark_text(document, words) }
    }

    unsafe fn load(
        &self,
        document: *mut qobject::QQuickTextDocument,
        html: &QString,
        line_height: f64,
        quote_indent: f64,
    ) {
        // SAFETY: as above.
        unsafe {
            let html = QString::from(&*long_words::part_html(&html.to_string()));
            qobject::load_text(document, &html, line_height, quote_indent);
        }
    }

    unsafe fn html(&self, document: *mut qobject::QQuickTextDocument) -> QString {
        // SAFETY: as above.
        let html = unsafe { qobject::text_html(document, 0, i32::MAX) };
        QString::from(&*long_words::join(&html.to_string()))
    }

    unsafe fn revision(&self, document: *mut qobject::QQuickTextDocument) -> i32 {
        // SAFETY: as above.
        unsafe { qobject::text_revision(document) }
    }

    unsafe fn states(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
    ) -> QStringList {
        // SAFETY: as above.
        unsafe { qobject::text_states(document, start, end) }
    }

    unsafe fn colour(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
    ) -> QString {
        // SAFETY: as above.
        unsafe { qobject::text_colour(document, start, end) }
    }

    unsafe fn toggle(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
        state: &QString,
    ) {
        // SAFETY: as above.
        unsafe {
            let on = !qobject::text_states(document, start, end)
                .contains(state, CaseSensitivity::CaseSensitive);
            qobject::set_text_state(document, start, end, state, on);
        }
    }

    unsafe fn set_colour(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
        colour: &QColor,
    ) {
        let colour = if colour.alpha() == 0 {
            &QColor::default()
        } else {
            colour
        };
        // SAFETY: as above.
        unsafe { qobject::set_text_colour(document, start, end, colour) }
    }

    unsafe fn clear_format(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
    ) {
        // SAFETY: as above.
        unsafe { qobject::clear_text_format(document, start, end) }
    }

    unsafe fn cursor_moved(&self, document: *mut qobject::QQuickTextDocument, position: i32) {
        // SAFETY: as above.
        unsafe { qobject::cursor_moved_in(document, position) }
    }

    unsafe fn end_empty_line(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
    ) -> bool {
        // SAFETY: as above.
        unsafe { qobject::end_empty_line_in(document, position) }
    }

    unsafe fn type_text(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
        text: &QString,
    ) -> bool {
        // SAFETY: as above.
        unsafe { qobject::type_text_in(document, position, text) }
    }

    unsafe fn paste(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
        primary: bool,
        plain: bool,
    ) -> QString {
        let clipboard = Clipboard {
            // Qt itself puts there what is selected, with the places of `long_words`.
            own: joined(&qobject::clipboard_own(primary)),
            html: joined(&qobject::clipboard_html(primary)),
            text: joined(&qobject::clipboard_text(primary)),
            picture: qobject::clipboard_has_picture(primary),
            files: !qobject::clipboard_files(primary).is_empty(),
        };
        // SAFETY: as above.
        let has_picture =
            |name: &str| unsafe { qobject::has_picture(document, &QString::from(name)) };
        let pasted = paste::paste(&clipboard, plain, has_picture);
        let said = QString::from(if matches!(pasted, Paste::Part(_)) {
            "part"
        } else {
            "text"
        });
        let (html, text) = match pasted {
            // What is selected stays when there is nothing to put in its place.
            Paste::Part(text) if text.is_empty() => return said,
            Paste::Html(html) => (
                QString::from(&*long_words::part_html(&html)),
                QString::default(),
            ),
            Paste::Text(text) | Paste::Part(text) => (
                QString::default(),
                QString::from(&*long_words::part_text(&text)),
            ),
            Paste::Picture => return QString::from("picture"),
            Paste::Files => return QString::from("files"),
            Paste::Nothing => return QString::default(),
        };
        // SAFETY: as above.
        unsafe { qobject::insert_text(document, start, end, &html, &text) };
        said
    }

    unsafe fn copy(&self, document: *mut qobject::QQuickTextDocument, start: i32, end: i32) {
        // SAFETY: as above.
        let own = unsafe { qobject::text_html(document, start, end) };
        let own = joined(&own);
        if let Some((html, text)) = paste::copy(&own) {
            let own = QString::from(&own);
            qobject::set_clipboard(&QString::from(&html), &QString::from(&text), &own);
        } else {
            tracing::warn!("the selection is longer than a message; nothing was copied");
        }
    }

    unsafe fn link_at(&self, document: *mut qobject::QQuickTextDocument, position: i32) -> QString {
        // SAFETY: as above.
        unsafe { qobject::link_target_at(document, position) }
    }

    unsafe fn link_range(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
    ) -> qobject::QList_i32 {
        // SAFETY: as above.
        unsafe { qobject::link_range_at(document, position) }
    }

    unsafe fn set_link(
        &self,
        document: *mut qobject::QQuickTextDocument,
        start: i32,
        end: i32,
        text: &QString,
        address: &QString,
    ) -> bool {
        let Some(target) = link_target(&address.to_string()) else {
            return false;
        };
        // Without words of its own a link shows where it goes.
        let shown = if text.trimmed().is_empty() {
            address.trimmed()
        } else {
            text.clone()
        };
        // SAFETY: as above.
        unsafe { qobject::set_text_link(document, start, end, &shown, &QString::from(&target)) };
        true
    }

    unsafe fn remove_link(&self, document: *mut qobject::QQuickTextDocument, position: i32) {
        // SAFETY: as above.
        unsafe { qobject::remove_text_link(document, position) }
    }

    unsafe fn add_picture(
        &self,
        document: *mut qobject::QQuickTextDocument,
        name: &QString,
        bytes: &QByteArray,
    ) -> bool {
        // SAFETY: as above.
        unsafe { qobject::add_text_picture(document, name, bytes) }
    }

    unsafe fn insert_picture(
        &self,
        document: *mut qobject::QQuickTextDocument,
        position: i32,
        name: &QString,
        width: i32,
    ) {
        // SAFETY: as above.
        unsafe { qobject::insert_text_picture(document, position, name, width) }
    }

    unsafe fn picture_at(&self, document: *mut qobject::QQuickTextDocument, position: i32) -> i32 {
        // SAFETY: as above.
        unsafe { qobject::picture_position(document, position) }
    }

    unsafe fn picture_name(&self, document: *mut qobject::QQuickTextDocument, at: i32) -> QString {
        // SAFETY: as above.
        unsafe { qobject::picture_name_at(document, at) }
    }

    unsafe fn picture_size(
        &self,
        document: *mut qobject::QQuickTextDocument,
        at: i32,
    ) -> qobject::QList_i32 {
        // SAFETY: as above.
        unsafe { qobject::picture_size_at(document, at) }
    }

    unsafe fn set_picture_width(
        &self,
        document: *mut qobject::QQuickTextDocument,
        at: i32,
        width: i32,
    ) {
        // SAFETY: as above.
        unsafe { qobject::set_picture_width_at(document, at, width) }
    }

    unsafe fn picture_description(
        &self,
        document: *mut qobject::QQuickTextDocument,
        at: i32,
    ) -> QString {
        // SAFETY: as above.
        unsafe { qobject::picture_description_at(document, at) }
    }

    unsafe fn set_picture_description(
        &self,
        document: *mut qobject::QQuickTextDocument,
        at: i32,
        description: &QString,
    ) {
        // SAFETY: as above.
        unsafe { qobject::set_picture_description_at(document, at, description) }
    }

    unsafe fn quote_bars(&self, document: *mut qobject::QQuickTextDocument) -> qobject::QList_i32 {
        // SAFETY: as above.
        unsafe { qobject::quote_bars_of(document) }
    }

    fn offered_link(&self) -> QString {
        paste::offered_link(&qobject::clipboard_text(false).to_string())
            .map(|link| QString::from(&link))
            .unwrap_or_default()
    }

    fn shown_link(&self, target: &QString) -> QString {
        QString::from(paste::shown_link(&target.to_string()))
    }

    fn copy_link(&self, target: &QString) {
        qobject::set_clipboard(&QString::default(), target, &QString::default());
    }
}
