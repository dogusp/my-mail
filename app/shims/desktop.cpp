#include "desktop.h"

#include <QtCore/QBuffer>
#include <QtCore/QByteArray>
#include <QtCore/QCoreApplication>
#include <QtCore/QEvent>
#include <QtCore/QLocale>
#include <QtCore/QMetaObject>
#include <QtCore/QObject>
#include <QtGui/QAccessible>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QIcon>
#include <QtGui/QImageReader>
#include <QtGui/QInputMethodQueryEvent>
#include <QtGui/QPixmap>
#include <QtGui/QScreen>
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

QRectF windowRoom(QObject* object)
{
    const auto* window = qobject_cast<QWindow*>(object);
    const QScreen* screen = window && window->screen() ? window->screen() : QGuiApplication::primaryScreen();
    return screen ? QRectF(screen->availableGeometry()) : QRectF();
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

QString systemGroupSeparator()
{
    return QLocale::system().groupSeparator();
}

void setIconNumber(int number)
{
    qGuiApp->setBadgeNumber(number);
}

std::uint64_t windowHandle(QObject* window)
{
    auto* one = qobject_cast<QWindow*>(window);
    return one ? static_cast<std::uint64_t>(one->winId()) : 0;
}

QString frontWindow()
{
    const QWindow* window = QGuiApplication::focusWindow();
    if (!window)
        return {};
    return window->objectName().isEmpty() ? QStringLiteral("window") : window->objectName();
}

bool mainScreenListens()
{
    const QWindow* window = mainWindow();
    return window && window->property("mainScreenListens").toBool();
}

std::int32_t keyboardWritesIn()
{
    QObject* object = QGuiApplication::focusObject();
    if (!object)
        return 0;
    QInputMethodQueryEvent query(Qt::ImEnabled | Qt::ImReadOnly);
    QCoreApplication::sendEvent(object, &query);
    if (!query.value(Qt::ImEnabled).toBool() || query.value(Qt::ImReadOnly).toBool())
        return 0;
    const QString name = object->objectName();
    return name == QLatin1String("bodyArea") || name == QLatin1String("signatureArea") ? 2 : 1;
}

void showMainWindow()
{
    if (QWindow* window = mainWindow(); window && !window->isVisible())
        window->show();
}

void stayWithoutWindows()
{
    class Keeper final : public QObject {
    public:
        using QObject::QObject;

        // Qt then asks every window to close, and goes on only when all do.
        bool eventFilter(QObject* watched, QEvent* event) override
        {
            if (watched == qGuiApp && event->type() == QEvent::Quit) {
                if (QWindow* window = mainWindow())
                    QMetaObject::invokeMethod(window, "settleForQuit", Qt::DirectConnection);
            }
            return QObject::eventFilter(watched, event);
        }
    };
    QGuiApplication::setQuitOnLastWindowClosed(false);
    auto* keeper = new Keeper(qGuiApp);
    qGuiApp->installEventFilter(keeper);
    // At the start the windows are only being made: this counts from when there was one. Qt also says it when the icon in the
    // Dock is pressed while my-mail is the active program (`applicationShouldHandleReopen` in qcocoaapplicationdelegate.mm).
    auto* seen = new bool(false);
    QObject::connect(keeper, &QObject::destroyed, [seen] { delete seen; });
    QObject::connect(qGuiApp, &QGuiApplication::focusWindowChanged, keeper, [seen](const QWindow* window) {
        *seen = *seen || window;
    });
    QObject::connect(qGuiApp, &QGuiApplication::applicationStateChanged, keeper, [seen](Qt::ApplicationState state) {
        if (state != Qt::ApplicationActive || !*seen)
            return;
        const auto windows = QGuiApplication::topLevelWindows();
        for (const QWindow* window : windows) {
            if (window->isVisible())
                return;
        }
        showMainWindow();
        if (QWindow* window = mainWindow())
            window->requestActivate();
    });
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

bool useNoIconTheme()
{
    // Every icon of ours is in the program. Qt Quick's `IconImage` asks the theme all the same each time it is laid out, and one without a
    // picture at that moment is looked for in every folder of every theme on the disk. An empty list means the system's folders to Qt.
    const QStringList nowhere{QStringLiteral(":/my-mail/no-icon-theme")};
    QIcon::setThemeSearchPaths(nowhere);
    QIcon::setFallbackSearchPaths(nowhere);
    return QIcon::themeSearchPaths() == nowhere && QIcon::fallbackSearchPaths() == nowhere && !QIcon::hasThemeIcon(QStringLiteral("folder"));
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
