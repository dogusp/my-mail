#include "desktop.h"

#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>

namespace mymail {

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

} // namespace mymail
