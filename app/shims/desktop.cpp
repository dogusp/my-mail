#include "desktop.h"

#include <QtCore/QBuffer>
#include <QtCore/QByteArray>
#include <QtCore/QLocale>
#include <QtCore/QObject>
#include <QtGui/QAccessible>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QImageReader>
#include <QtGui/QPixmap>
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

bool screenReaderActive()
{
    return QAccessible::isActive();
}

void followScreenReader(rust::Fn<void(bool)> changed)
{
    class Observer final : public QAccessible::ActivationObserver {
    public:
        explicit Observer(rust::Fn<void(bool)> told) : m_told(told) {}
        void accessibilityActiveChanged(bool active) override { m_told(active); }

    private:
        rust::Fn<void(bool)> m_told;
    };
    // Qt keeps the pointer for as long as it runs.
    static Observer observer(changed);
    QAccessible::installActivationObserver(&observer);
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

bool setWindowIcon(rust::Slice<const std::uint8_t> svg)
{
    QByteArray data(reinterpret_cast<const char*>(svg.data()), static_cast<qsizetype>(svg.size()));
    QIcon icon;
    // What title bars, taskbars and window switchers ask for, up to twice their size.
    for (const int size : {16, 22, 24, 32, 48, 64, 128, 256}) {
        QBuffer buffer(&data);
        QImageReader reader(&buffer, "svg");
        reader.setScaledSize(QSize(size, size));
        const QImage image = reader.read();
        if (image.isNull())
            return false;
        icon.addPixmap(QPixmap::fromImage(image));
    }
    QGuiApplication::setWindowIcon(icon);
    return true;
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
