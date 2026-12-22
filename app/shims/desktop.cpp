#include "desktop.h"

#include <QtCore/QByteArray>
#include <QtCore/QLocale>
#include <QtCore/QObject>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>

namespace mymail {

namespace {

QWindow* mainWindow()
{
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow* window : windows) {
        if (window->objectName() == QLatin1String("mainWindow"))
            return window;
    }
    return nullptr;
}

} // namespace

void copyToClipboard(const QString& text)
{
    if (QClipboard* clipboard = QGuiApplication::clipboard())
        clipboard->setText(text, QClipboard::Clipboard);
}

std::uint64_t x11WindowId()
{
    if (QGuiApplication::platformName() != QStringLiteral("xcb"))
        return 0;
    QWindow* window = QGuiApplication::focusWindow();
    if (!window) {
        const auto windows = QGuiApplication::topLevelWindows();
        for (QWindow* candidate : windows) {
            if (candidate->isVisible()) {
                window = candidate;
                break;
            }
        }
    }
    return window ? static_cast<std::uint64_t>(window->winId()) : 0;
}

void followActiveWindow(rust::Fn<void(bool)> changed)
{
    const auto tell = [changed](const QWindow* active) {
        changed(active && active->objectName() == QLatin1String("mainWindow"));
    };
    QObject::connect(qGuiApp, &QGuiApplication::focusWindowChanged, qGuiApp, tell);
    tell(QGuiApplication::focusWindow());
}

std::uint64_t raiseMainWindow(const QString& token, bool activate)
{
    QWindow* window = mainWindow();
    if (!window)
        return 0;
    window->setWindowStates(window->windowStates() & ~Qt::WindowMinimized);
    window->raise();
    if (QGuiApplication::platformName() == QLatin1String("xcb")) {
        if (activate)
            window->requestActivate();
        return static_cast<std::uint64_t>(window->winId());
    }
    // Where Qt's Wayland plugin takes the token from (QWindow::requestActivate); it takes it away again.
    if (!token.isEmpty())
        qputenv("XDG_ACTIVATION_TOKEN", token.toUtf8());
    window->requestActivate();
    return 0;
}

void allowNewWindow(const QString& token)
{
    // Qt's Wayland plugin takes it when the next window is shown. On X11 the new window has the focus by the
    // window manager's own rules.
    if (QGuiApplication::platformName() != QLatin1String("xcb"))
        qputenv("XDG_ACTIVATION_TOKEN", token.toUtf8());
}

QString systemDateFormat()
{
    return QLocale::system().dateFormat(QLocale::ShortFormat);
}

QString systemTimeFormat()
{
    return QLocale::system().timeFormat(QLocale::ShortFormat);
}

QString qtVersion()
{
    return QString::fromLatin1(qVersion());
}

int systemFirstDayOfWeek()
{
    return static_cast<int>(QLocale::system().firstDayOfWeek());
}

} // namespace mymail
