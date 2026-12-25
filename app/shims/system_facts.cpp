#include "my-mail/shims/system_facts.h"

#include <QtCore/QEvent>
#include <QtCore/QObject>
#include <QtCore/QTimer>
#include <QtGui/QAccessibilityHints>
#include <QtGui/QGuiApplication>
#include <QtGui/QPalette>
#include <QtGui/QStyleHints>
#include <QtNetwork/QNetworkInformation>

#include "my-mail/src/bridge/system_facts.cxxqt.h"

namespace {

void tellLook()
{
    const auto* hints = QGuiApplication::styleHints();
    const auto* accessibility = hints->accessibility();
    SystemScheme scheme = SystemScheme::Unknown;
    if (hints->colorScheme() == Qt::ColorScheme::Dark)
        scheme = SystemScheme::Dark;
    else if (hints->colorScheme() == Qt::ColorScheme::Light)
        scheme = SystemScheme::Light;
    const QColor accent = QGuiApplication::palette().color(QPalette::Active, QPalette::Accent);
    tellSystemLook(scheme, accessibility->contrastPreference() == Qt::ContrastPreference::HighContrast,
        accessibility->motionPreference() == Qt::MotionPreference::ReducedMotion, accent.rgb());
}

void tellNetwork()
{
    const auto* network = QNetworkInformation::instance();
    using Reachability = QNetworkInformation::Reachability;
    SystemReach reach = SystemReach::Unknown;
    switch (network->reachability()) {
    case Reachability::Unknown:
        break;
    case Reachability::Disconnected:
        reach = SystemReach::Nowhere;
        break;
    case Reachability::Local:
    case Reachability::Site:
        reach = SystemReach::Nearby;
        break;
    case Reachability::Online:
        reach = SystemReach::Internet;
        break;
    }
    tellSystemNetwork(reach, network->isBehindCaptivePortal(), network->isMetered());
}

void followNetwork(QObject* context)
{
    // Without its plugin nothing is told, and the network stays unknown.
    if (!QNetworkInformation::loadBackendByFeatures(QNetworkInformation::Feature::Reachability)) {
        noSystemNetwork();
        return;
    }
    const auto* network = QNetworkInformation::instance();
    QObject::connect(network, &QNetworkInformation::reachabilityChanged, context, tellNetwork);
    QObject::connect(network, &QNetworkInformation::isBehindCaptivePortalChanged, context, tellNetwork);
    QObject::connect(network, &QNetworkInformation::isMeteredChanged, context, tellNetwork);
    tellNetwork();
}

// The accent colour is in the application's palette, whose change is an event and no signal.
class Follower final : public QObject
{
public:
    using QObject::QObject;

    bool eventFilter(QObject* watched, QEvent* event) override
    {
        if (event->type() == QEvent::ApplicationPaletteChange && watched == parent())
            tellLook();
        return QObject::eventFilter(watched, event);
    }
};

} // namespace

void mymail::followSystem()
{
    auto* follower = new Follower(qGuiApp);
    qGuiApp->installEventFilter(follower);
    const auto* hints = QGuiApplication::styleHints();
    const auto* accessibility = hints->accessibility();
    QObject::connect(hints, &QStyleHints::colorSchemeChanged, follower, tellLook);
    QObject::connect(accessibility, &QAccessibilityHints::contrastPreferenceChanged, follower, tellLook);
    QObject::connect(accessibility, &QAccessibilityHints::motionPreferenceChanged, follower, tellLook);
    tellLook();
    // Its plugin is loaded for it: after the first frame is soon enough.
    QTimer::singleShot(0, follower, [follower] { followNetwork(follower); });
}

std::int32_t mymail::doubleClickInterval()
{
    return QGuiApplication::styleHints()->mouseDoubleClickInterval();
}

void mymail::changeAccent(std::uint32_t accent)
{
    QPalette palette = QGuiApplication::palette();
    palette.setColor(QPalette::Accent, QColor::fromRgb(accent));
    QGuiApplication::setPalette(palette);
}
