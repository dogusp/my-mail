//! `BodyText`: the QML singleton that gives a plain-text body its line height, its quote indents
//! and its link colours (ARCHITECTURE §9.5), through the C++ shim (`app/shims/body_text.cpp`). It
//! holds nothing and decides nothing: the view says how it looks and the core where.

// `style` takes the parts of one look; the bridge lets no function have an attribute of its own.
#![allow(clippy::too_many_arguments)]

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qcolor.h");
        /// Qt's colour type.
        type QColor = cxx_qt_lib::QColor;

        include!("cxx-qt-lib/core/qlist/qlist_i32.h");
        /// Qt's list of integers.
        type QList_i32 = cxx_qt_lib::QList<i32>;

        include!(<QtQuick/QQuickTextDocument>);
        /// The document behind a QML `TextEdit`.
        type QQuickTextDocument;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/body_text.h");

        /// See `app/shims/body_text.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "styleBody"]
        unsafe fn style_body(
            document: *mut QQuickTextDocument,
            line_height: f64,
            quote_indent: f64,
            quote_colour: &QColor,
            link_colour: &QColor,
            quotes: &QList_i32,
            links: &QList_i32,
        );

        /// See `app/shims/body_text.h`.
        ///
        /// # Safety
        ///
        /// `document` is null or a living document, on Qt's thread.
        #[cxx_name = "styleTitle"]
        unsafe fn style_title(document: *mut QQuickTextDocument, line_height: f64);
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type BodyText = super::BodyTextRust;

        /// Styles the text of `document`: `quotes` is start, length and depth of each quoted
        /// part, `links` start and length of each link, in the text's positions.
        ///
        /// # Safety
        ///
        /// QML calls it, with the `textDocument` of a living `TextEdit` or nothing.
        #[qinvokable]
        unsafe fn style(
            self: &BodyText,
            document: *mut QQuickTextDocument,
            line_height: f64,
            quote_indent: f64,
            quote_colour: &QColor,
            link_colour: &QColor,
            quotes: &QList_i32,
            links: &QList_i32,
        );

        /// Gives a title in `document` lines of at least this height.
        ///
        /// # Safety
        ///
        /// As for `style`.
        #[qinvokable]
        #[cxx_name = "styleTitle"]
        unsafe fn style_heading(
            self: &BodyText,
            document: *mut QQuickTextDocument,
            line_height: f64,
        );
    }
}

/// The Rust side of `BodyText`, which has no state.
#[derive(Default)]
pub struct BodyTextRust;

impl qobject::BodyText {
    unsafe fn style(
        &self,
        document: *mut qobject::QQuickTextDocument,
        line_height: f64,
        quote_indent: f64,
        quote_colour: &qobject::QColor,
        link_colour: &qobject::QColor,
        quotes: &qobject::QList_i32,
        links: &qobject::QList_i32,
    ) {
        // SAFETY: the pointer comes from QML, which calls on Qt's thread and gives a document that
        // is alive during the call, or null, which the shim checks.
        unsafe {
            qobject::style_body(
                document,
                line_height,
                quote_indent,
                quote_colour,
                link_colour,
                quotes,
                links,
            );
        }
    }

    unsafe fn style_heading(&self, document: *mut qobject::QQuickTextDocument, line_height: f64) {
        // SAFETY: as in `style`.
        unsafe { qobject::style_title(document, line_height) }
    }
}
