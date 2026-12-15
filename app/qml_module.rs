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
    ("qml/Controls/Avatar.qml", false),
    ("qml/Controls/Button.qml", false),
    ("qml/Controls/CopyBox.qml", false),
    ("qml/Controls/Dialog.qml", false),
    ("qml/Controls/FloatingSurface.qml", false),
    ("qml/Controls/FocusRing.qml", false),
    ("qml/Controls/Icon.qml", false),
    ("qml/Controls/IconButton.qml", false),
    ("qml/Controls/Kbd.qml", false),
    ("qml/Controls/Label.qml", false),
    ("qml/Controls/Menu.qml", false),
    ("qml/Controls/MenuItem.qml", false),
    ("qml/Controls/MenuSeparator.qml", false),
    ("qml/Controls/Spinner.qml", false),
    ("qml/Controls/TextButton.qml", false),
    ("qml/Controls/TextField.qml", false),
    ("qml/Controls/Toast.qml", false),
    ("qml/Controls/ToolTip.qml", false),
    ("qml/Views/AccountRow.qml", false),
    ("qml/Views/AccountsPage.qml", false),
    ("qml/Views/SettingsDialog.qml", false),
    ("qml/Views/SignInCard.qml", false),
    ("qml/Views/SignInDialog.qml", false),
    ("qml/Views/ToastHost.qml", false),
];

/// Every file the QML loads by URL: fonts and icons.
#[allow(dead_code)]
const RESOURCES: &[&str] = &[
    "resources/fonts/UbuntuSans-Variable.ttf",
    "resources/fonts/UbuntuSans-Italic-Variable.ttf",
    "resources/fonts/UbuntuSansMono-Variable.ttf",
    "resources/fonts/UbuntuSansMono-Italic-Variable.ttf",
    "resources/icons/check.svg",
    "resources/icons/chevron-down.svg",
    "resources/icons/chevron-left.svg",
    "resources/icons/chevron-right.svg",
    "resources/icons/error.svg",
    "resources/icons/grip.svg",
    "resources/icons/info.svg",
    "resources/icons/lock.svg",
    "resources/icons/mail.svg",
    "resources/icons/more.svg",
    "resources/icons/offline.svg",
    "resources/icons/warning.svg",
    "resources/icons/window-close.svg",
    "resources/icons/window-maximize.svg",
    "resources/icons/window-minimize.svg",
    "resources/icons/window-restore.svg",
];

/// The Rust files that define bridge objects of the module.
#[allow(dead_code)]
const BRIDGE_FILES: &[&str] = &[
    "src/bridge/accounts.rs",
    "src/bridge/desktop.rs",
    "src/bridge/engine_policy.rs",
    "src/bridge/session.rs",
    "src/bridge/settings.rs",
    "src/bridge/sign_in.rs",
    "src/bridge/toasts.rs",
];

/// The C++ shims (ARCHITECTURE §2): compiled into the application, headers next to them.
#[allow(dead_code)]
const SHIM_FILES: &[&str] = &["shims/desktop.cpp", "shims/engine_policy.cpp"];
