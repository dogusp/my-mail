//! The QML engine's security policy and the window system's name, from the C++ shim
//! (`app/shims/engine_policy.cpp`).

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qqmlapplicationengine.h");
        /// Qt's QML application engine.
        type QQmlApplicationEngine = cxx_qt_lib::QQmlApplicationEngine;
        include!("cxx-qt-lib/qguiapplication.h");
        /// Qt's application.
        type QGuiApplication = cxx_qt_lib::QGuiApplication;
        include!("cxx-qt-lib/qbytearray.h");
        /// Qt's bytes.
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/engine_policy.h");

        /// Refuses every network request but `qrc:` and limits QML imports to the
        /// application's resources and Qt's own QML directory. Call before loading anything.
        #[cxx_name = "secureEngine"]
        fn secure_engine(engine: Pin<&mut QQmlApplicationEngine>);

        /// Qt's application, told the name of the program and nothing else of the command line.
        #[cxx_name = "newApplication"]
        fn new_application(program: &QByteArray) -> UniquePtr<QGuiApplication>;

        /// The import paths `secure_engine` sets.
        #[cxx_name = "allowedImportPaths"]
        fn allowed_import_paths() -> QStringList;

        /// The window system Qt uses ("wayland", "xcb", "offscreen"...). Valid once the
        /// application object exists.
        #[cxx_name = "platformName"]
        fn platform_name() -> QString;
    }
}
