// The contents of the `MyMail` QML module, in one place.
//
// `build.rs` compiles exactly these files into the application, and `tests/qml.rs` builds the
// QML test import tree from the same list, so the tests see the module the application ships.
// Paths are relative to `app/`; inside the module they keep that path
// (`qrc:/qt/qml/MyMail/qml/Main.qml`, `qrc:/qt/qml/MyMail/resources/...`).

/// The module's URI, as QML imports it.
#[allow(dead_code)]
const QML_URI: &str = "MyMail";

/// Every QML file of the module and whether it is a singleton.
#[allow(dead_code)]
const QML_FILES: &[(&str, bool)] = &[
    ("qml/Main.qml", false),
    ("qml/Theme.qml", true),
    ("qml/Controls/Button.qml", false),
    ("qml/Controls/FocusRing.qml", false),
    ("qml/Controls/Icon.qml", false),
    ("qml/Controls/IconButton.qml", false),
    ("qml/Controls/Label.qml", false),
    ("qml/Controls/ToolTip.qml", false),
];

/// Every file the QML loads by URL: fonts and icons.
#[allow(dead_code)]
const RESOURCES: &[&str] = &[
    "resources/fonts/UbuntuSans-Variable.ttf",
    "resources/fonts/UbuntuSans-Italic-Variable.ttf",
    "resources/fonts/UbuntuSansMono-Variable.ttf",
    "resources/fonts/UbuntuSansMono-Italic-Variable.ttf",
    "resources/icons/window-close.svg",
    "resources/icons/window-maximize.svg",
    "resources/icons/window-minimize.svg",
    "resources/icons/window-restore.svg",
    "resources/icons/mail.svg",
];

/// The Rust files that define bridge objects of the module.
#[allow(dead_code)]
const BRIDGE_FILES: &[&str] = &["src/bridge/engine_policy.rs", "src/bridge/session.rs"];

/// The C++ shims (ARCHITECTURE §2): compiled into the application, headers next to them.
#[allow(dead_code)]
const SHIM_FILES: &[&str] = &["shims/engine_policy.cpp"];
