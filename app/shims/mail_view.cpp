#include "my-mail/shims/mail_view.h"

#include <memory>
#include <utility>

#include <QtCore/QBuffer>
#include <QtCore/QCoreApplication>
#include <QtCore/QHash>
#include <QtCore/QMetaObject>
#include <QtCore/QMultiMap>
#include <QtCore/QPointer>
#include <QtCore/QUrl>
#include <QtGui/QAccessible>
#include <QtGui/QGuiApplication>
#include <QtGui/QImage>
#include <QtGui/QKeyEvent>
#include <QtGui/QStyleHints>
#include <QtGui/QWheelEvent>
#include <QtQuick/QQuickItem>
#include <QtQuick/QQuickItemGrabResult>
#include <QtQuick/QQuickWindow>
#include <QtWebEngineCore/QWebEngineClientHints>
#include <QtWebEngineCore/QWebEngineCookieStore>
#include <QtWebEngineCore/QWebEngineUrlRequestInfo>
#include <QtWebEngineCore/QWebEngineUrlRequestInterceptor>
#include <QtWebEngineCore/QWebEngineUrlRequestJob>
#include <QtWebEngineCore/QWebEngineUrlScheme>
#include <QtWebEngineCore/QWebEngineUrlSchemeHandler>
#include <QtWebEngineQuick/QQuickWebEngineProfile>

#include "my-mail/shims/mail_sandbox.h"
#include "my-mail/src/bridge/mail_engine.cxxqt.h"

namespace {

const QByteArray messageScheme = QByteArrayLiteral("my-mail-message");
const QByteArray partScheme = QByteArrayLiteral("my-mail-cid");

rust::Str view(const QByteArray& text)
{
    return rust::Str(text.constData(), static_cast<std::size_t>(text.size()));
}

QByteArray bytes(const rust::Vec<std::uint8_t>& from)
{
    return QByteArray(reinterpret_cast<const char*>(from.data()), static_cast<qsizetype>(from.size()));
}

QByteArray bytes(const rust::String& from)
{
    return QByteArray(from.data(), static_cast<qsizetype>(from.size()));
}

// Every request the engine wants to make comes here first, on Qt's thread, redirected ones again.
class Interceptor final : public QWebEngineUrlRequestInterceptor
{
public:
    using QWebEngineUrlRequestInterceptor::QWebEngineUrlRequestInterceptor;

    void interceptRequest(QWebEngineUrlRequestInfo& info) override
    {
        mymail::MailPurpose purpose = mymail::MailPurpose::Other;
        if (info.requestMethod() == "GET" && !info.isDownload()) {
            if (info.resourceType() == QWebEngineUrlRequestInfo::ResourceTypeMainFrame)
                purpose = mymail::MailPurpose::Page;
            else if (info.resourceType() == QWebEngineUrlRequestInfo::ResourceTypeImage)
                purpose = mymail::MailPurpose::Picture;
        }
        const QByteArray url = info.requestUrl().toEncoded();
        const QByteArray initiator = info.initiator().toEncoded();
        const mymail::MailVerdict verdict =
            mymail::judgeMailRequest(view(url), purpose, view(initiator));
        if (!verdict.redirect.empty())
            info.redirect(QUrl::fromEncoded(bytes(verdict.redirect)));
        else
            info.block(!verdict.pass);
    }
};

// Answers our two schemes; no other one is answered by anything.
class Handler final : public QWebEngineUrlSchemeHandler
{
public:
    using QWebEngineUrlSchemeHandler::QWebEngineUrlSchemeHandler;

    void requestStarted(QWebEngineUrlRequestJob* job) override
    {
        if (job->requestMethod() != "GET") {
            job->fail(QWebEngineUrlRequestJob::RequestDenied);
            return;
        }
        const std::uint64_t number = ++last;
        const QByteArray url = job->requestUrl().toEncoded();
        const QByteArray initiator = job->initiator().toEncoded();
        const mymail::MailAnswer answer =
            mymail::answerMailRequest(view(url), view(initiator), number);
        switch (answer.kind) {
        case mymail::MailAnswerKind::Page: {
            QMultiMap<QByteArray, QByteArray> headers;
            headers.insert(QByteArrayLiteral("Content-Security-Policy"), bytes(answer.policy));
            headers.insert(QByteArrayLiteral("Referrer-Policy"), QByteArrayLiteral("no-referrer"));
            headers.insert(QByteArrayLiteral("X-Content-Type-Options"), QByteArrayLiteral("nosniff"));
            headers.insert(QByteArrayLiteral("X-DNS-Prefetch-Control"), QByteArrayLiteral("off"));
            reply(job, headers, QByteArrayLiteral("text/html; charset=utf-8"), bytes(answer.body));
            return;
        }
        case mymail::MailAnswerKind::Picture:
            reply(job, {}, bytes(answer.media_type), bytes(answer.body));
            return;
        case mymail::MailAnswerKind::Later:
            waiting.insert(number, job);
            connect(job, &QObject::destroyed, this, [this, number] {
                if (waiting.remove(number) > 0)
                    mymail::mailRequestOver(number);
            });
            return;
        default:
            job->fail(QWebEngineUrlRequestJob::RequestDenied);
        }
    }

    QWebEngineUrlRequestJob* take(std::uint64_t number)
    {
        return waiting.take(number);
    }

    // The same name can stand for another picture in the next message: nothing is kept.
    static void reply(QWebEngineUrlRequestJob* job, QMultiMap<QByteArray, QByteArray> headers,
                      const QByteArray& mediaType, const QByteArray& body)
    {
        headers.insert(QByteArrayLiteral("Cache-Control"), QByteArrayLiteral("no-store"));
        job->setAdditionalResponseHeaders(headers);
        auto* device = new QBuffer(job);
        device->setData(body);
        device->open(QIODevice::ReadOnly);
        job->reply(mediaType, device);
    }

private:
    std::uint64_t last = 0;
    QHash<std::uint64_t, QWebEngineUrlRequestJob*> waiting;
};

// Children of the application object.
QPointer<QQuickWebEngineProfile> profile;
QPointer<Handler> handler;

// The engine hands a key it has no use for to the item it is in, and to that one only. This hands it
// on to the items around that one, as Qt does with every other item's. Two things never get to the
// engine, which would keep them: Esc, the way out, and the wheel when the page is at its end in that
// direction or fits its view, so what is around it scrolls.
class Climber final : public QObject
{
public:
    explicit Climber(QQuickItem* view) : QObject(view), view(view)
    {
        connect(view, &QQuickItem::parentChanged, this, &Climber::watch);
        connect(view, &QQuickItem::childrenChanged, this, &Climber::watch);
        watch();
    }

    bool eventFilter(QObject* watched, QEvent* event) override
    {
        auto* item = qobject_cast<QQuickItem*>(watched);
        if (!item || climbing)
            return false;
        if (item->parentItem() == view) {
            if (event->type() == QEvent::HoverEnter) {
                enter(item, static_cast<const QHoverEvent*>(event));
                return false;
            }
            if (event->type() == QEvent::Wheel) {
                if (takesWheel(static_cast<const QWheelEvent*>(event)))
                    return false;
            } else if (!isEscape(event)) {
                return false;
            }
            if (event->type() == QEvent::ShortcutOverride) {
                event->ignore();
                return true;
            }
            item = view->parentItem();
        }
        switch (event->type()) {
        case QEvent::Wheel:
        case QEvent::KeyPress:
        case QEvent::KeyRelease:
            break;
        default:
            return false;
        }
        climbing = true;
        QPointer<QQuickItem> next = item;
        bool accepted = false;
        while (next && !accepted) {
            const QPointer<QQuickItem> above = next->parentItem();
            if (event->type() == QEvent::Wheel) {
                const auto* wheel = static_cast<QWheelEvent*>(event);
                QWheelEvent copy(next->mapFromGlobal(wheel->globalPosition()),
                                 wheel->globalPosition(), wheel->pixelDelta(), wheel->angleDelta(),
                                 wheel->buttons(), wheel->modifiers(), wheel->phase(),
                                 wheel->inverted(), wheel->source(), wheel->pointingDevice());
                copy.setTimestamp(wheel->timestamp());
                copy.ignore();
                QCoreApplication::sendEvent(next, &copy);
                accepted = copy.isAccepted();
            } else {
                event->accept();
                QCoreApplication::sendEvent(next, event);
                accepted = event->isAccepted();
            }
            next = above;
        }
        climbing = false;
        event->setAccepted(accepted);
        return true;
    }

private:
    static bool isEscape(QEvent* event)
    {
        switch (event->type()) {
        case QEvent::ShortcutOverride:
        case QEvent::KeyPress:
        case QEvent::KeyRelease:
            return static_cast<QKeyEvent*>(event)->key() == Qt::Key_Escape;
        default:
            return false;
        }
    }

    // The engine only listens to moves, and the first event of a pointer that comes is none: straight
    // from the scroll bar onto a link, it would not see it until the next one.
    void enter(QQuickItem* item, const QHoverEvent* entered)
    {
        QHoverEvent move(QEvent::HoverMove, entered->scenePosition(), entered->globalPosition(),
                         entered->oldPosF(), entered->modifiers(), entered->pointingDevice());
        climbing = true;
        QCoreApplication::sendEvent(item, &move);
        climbing = false;
    }

    // Whether the page scrolls with this event. A gesture on a touchpad stays with whom it moved
    // first; its beginning and its end, which move nothing, are the engine's, so it can count them.
    bool takesWheel(const QWheelEvent* event)
    {
        const QPoint delta = event->angleDelta().isNull() ? event->pixelDelta() : event->angleDelta();
        const bool gesture = event->phase() != Qt::NoScrollPhase;
        if (event->phase() == Qt::ScrollBegin || !gesture)
            owner = Owner::None;
        // With Ctrl it zooms, which is not the engine's to do.
        if (event->modifiers().testFlag(Qt::ControlModifier))
            return false;
        if (delta.isNull())
            return true;
        if (owner == Owner::None)
            owner = canScroll(delta) ? Owner::Page : Owner::Around;
        return owner == Owner::Page;
    }

    bool canScroll(QPoint delta) const
    {
        const bool sideways = qAbs(delta.x()) > qAbs(delta.y());
        const QPointF position = view->property("scrollPosition").toPointF();
        const QSizeF contents = view->property("contentsSize").toSizeF();
        const double at = sideways ? position.x() : position.y();
        const double end = sideways ? contents.width() - view->width() : contents.height() - view->height();
        const int towards = sideways ? delta.x() : delta.y();
        return towards > 0 ? at > 0 : at < end - 1;
    }

    // The items that get the engine's events: the one it is in, and its own inside it, where they
    // arrive. A filter is installed once, however often it is asked for.
    void watch()
    {
        if (QQuickItem* around = view->parentItem())
            around->installEventFilter(this);
        for (QQuickItem* inner : view->childItems())
            inner->installEventFilter(this);
    }

    enum class Owner { None, Page, Around };

    QQuickItem* view;
    Owner owner = Owner::None;
    bool climbing = false;
};

// What a page could do besides being shown.
constexpr const char* settingsOff[] = {
    "accelerated2dCanvasEnabled",
    "allowGeolocationOnInsecureOrigins",
    "allowRunningInsecureContent",
    "allowWindowActivationFromJavaScript",
    "autoLoadIconsForPage",
    "backForwardCacheEnabled",
    "dnsPrefetchEnabled",
    "errorPageEnabled",
    "focusOnNavigationEnabled",
    "forceDarkMode",
    "fullScreenSupportEnabled",
    "hyperlinkAuditingEnabled",
    "javascriptCanAccessClipboard",
    "javascriptCanOpenWindows",
    "javascriptCanPaste",
    "javascriptEnabled",
    "localContentCanAccessFileUrls",
    "localContentCanAccessRemoteUrls",
    "localStorageEnabled",
    "navigateOnDropEnabled",
    "pdfViewerEnabled",
    "pluginsEnabled",
    "printHeaderAndFooter",
    "readingFromCanvasEnabled",
    "screenCaptureEnabled",
    "showScrollBars",
    "spatialNavigationEnabled",
    "touchEventsApiEnabled",
    "touchIconsEnabled",
    "webGLEnabled",
};
constexpr const char* settingsOn[] = {
    "autoLoadImages",
    "linksIncludedInFocusChain",
    "playbackRequiresUserGesture",
    "webRTCPublicInterfacesOnly",
};

} // namespace

namespace mymail {

void prepareMailEngine()
{
    QCoreApplication::setAttribute(Qt::AA_ShareOpenGLContexts);
    // Secure, so that the pages count as such and so do the pictures in them. Not local, no access
    // to local files, no service workers, no fetch, and the page's policy holds for both.
    QWebEngineUrlScheme message(messageScheme);
    message.setSyntax(QWebEngineUrlScheme::Syntax::Host);
    message.setFlags(QWebEngineUrlScheme::SecureScheme);
    QWebEngineUrlScheme::registerScheme(message);
    QWebEngineUrlScheme part(partScheme);
    part.setSyntax(QWebEngineUrlScheme::Syntax::Path);
    part.setFlags(QWebEngineUrlScheme::SecureScheme);
    QWebEngineUrlScheme::registerScheme(part);
}

bool mailEngineSandboxWorks()
{
    static const bool works = trySandbox();
    return works;
}

QObject* mailEngineProfile()
{
    if (profile)
        return profile;
    // Without a name a profile keeps everything in memory, and here there is nothing to keep.
    auto* made = new QQuickWebEngineProfile(QString(), QCoreApplication::instance());
    if (!made->isOffTheRecord()) {
        delete made;
        return nullptr;
    }
    // The engine began with the profile. A screen reader that runs already is news to it, but it only builds
    // what one reads when it is told of a change (ARCHITECTURE §7.2): it is told now.
    if (QAccessible::isActive())
        QAccessible::setActive(true);
    made->setHttpCacheType(QQuickWebEngineProfile::NoCache);
    made->setPersistentCookiesPolicy(QQuickWebEngineProfile::NoPersistentCookies);
    made->setPersistentPermissionsPolicy(
        QQuickWebEngineProfile::PersistentPermissionsPolicy::AskEveryTime);
    made->setSpellCheckEnabled(false);
    made->setPushServiceEnabled(false);
    made->clientHints()->setAllClientHintsEnabled(false);
    made->cookieStore()->setCookieFilter(
        [](const QWebEngineCookieStore::FilterRequest&) { return false; });
    // A download nobody accepts is cancelled; nobody listens.
    made->setUrlRequestInterceptor(new Interceptor(made));
    handler = new Handler(made);
    made->installUrlSchemeHandler(messageScheme, handler);
    made->installUrlSchemeHandler(partScheme, handler);
    profile = made;
    return profile;
}

void closeMailEngine()
{
    delete profile;
}

bool lockMailView(QObject* view)
{
    auto* item = qobject_cast<QQuickItem*>(view);
    if (!item)
        return false;
    auto* settings = view->property("settings").value<QObject*>();
    if (!settings)
        return false;
    const auto set = [settings](const char* name, const QVariant& value) {
        return settings->setProperty(name, value) && settings->property(name).toInt() == value.toInt();
    };
    bool all = true;
    for (const char* name : settingsOff)
        all = set(name, false) && all;
    for (const char* name : settingsOn)
        all = set(name, true) && all;
    // AllowUnknownUrlSchemesFromUserInteraction: a click on a `mailto:` link is reported as a
    // navigation, and refused as every other (MailEngineView.qml). Without a click there is none,
    // and with the policy that forbids them the click would not be told either.
    all = set("unknownUrlSchemePolicy", 2) && all;
    // Nothing is dropped into a message.
    item->setFlag(QQuickItem::ItemAcceptsDrops, false);
    new Climber(item);
    return all;
}

void lookAtMailView(QObject* view)
{
    auto* item = qobject_cast<QQuickItem*>(view);
    if (!item)
        return;
    const auto say = [view = QPointer<QQuickItem>(item)](bool drawn) {
        if (view)
            QMetaObject::invokeMethod(view, "looked", Qt::QueuedConnection, Q_ARG(bool, drawn));
    };
    // Without a window (the next message is shown already), or in one that is being closed, there is
    // nothing to look at, and Qt would warn of it.
    const auto* window = item->window();
    const bool seen = window && window->isVisible();
    // A few pixels tell as much as all.
    const QSharedPointer<QQuickItemGrabResult> grab =
        seen ? item->grabToImage(QSize(8, 8)) : QSharedPointer<QQuickItemGrabResult>();
    if (!grab) {
        say(false);
        return;
    }
    // Until Qt is done with it the grab is connected to the window's signals on the render thread, and
    // Qt (6.12, QObject::~QObject and doActivate) does not bear that a receiver is destroyed while such
    // a signal is on its way: the render thread then jumps to an address that is gone. And while it draws
    // the grab the render thread holds it too (QQuickItem::grabToImage): were ours let go meanwhile, the
    // render thread would delete the grab, just as this thread sends its ready(). So a grab outlives its
    // view and goes when it is done, or with the window, whose render thread has ended.
    const auto kept = std::make_shared<QSharedPointer<QQuickItemGrabResult>>(grab);
    const auto letGo = [kept] { const auto last = std::exchange(*kept, {}); };
    QObject::connect(item->window(), &QObject::destroyed, grab.data(), letGo);
    QObject::connect(grab.data(), &QQuickItemGrabResult::ready, qApp, [kept, letGo, say] {
        const QImage image = (*kept)->image();
        const auto solid = [&image](int x, int y) {
            return image.valid(x, y) && qAlpha(image.pixel(x, y)) == 255;
        };
        say(solid(1, 1) && solid(6, 6));
        // Not before its own signal is over.
        QMetaObject::invokeMethod(qApp, letGo, Qt::QueuedConnection);
    });
}

void scrollMailView(QObject* view, double x, double y)
{
    auto* item = qobject_cast<QQuickItem*>(view);
    if (!item || !item->window())
        return;
    // The engine counts in turns of a mouse wheel: 120 is one, which moves the page by the
    // system's number of lines, of 20 pixels each.
    const double turn = 120.0 / (20.0 * qMax(1, QGuiApplication::styleHints()->wheelScrollLines()));
    const QPoint delta(qRound(-x * turn), qRound(-y * turn));
    if (delta.isNull())
        return;
    // The page scrolls whatever is under the pointer; the corner is the page itself. The engine
    // draws, and listens, in an item inside its own.
    const QPointF position(1, 1);
    while (QQuickItem* inner = item->childAt(position.x(), position.y()))
        item = inner;
    QWheelEvent event(position, item->mapToGlobal(position), QPoint(), delta, Qt::NoButton,
                      Qt::NoModifier, Qt::NoScrollPhase, false);
    QCoreApplication::sendEvent(item, &event);
}

void giveMailPicture(std::uint64_t request, rust::Str mediaType, rust::Slice<const std::uint8_t> body)
{
    if (!handler)
        return;
    if (QWebEngineUrlRequestJob* job = handler->take(request)) {
        Handler::reply(job, {},
                       QByteArray(mediaType.data(), static_cast<qsizetype>(mediaType.size())),
                       QByteArray(reinterpret_cast<const char*>(body.data()),
                                  static_cast<qsizetype>(body.size())));
    }
}

void refuseMailPicture(std::uint64_t request)
{
    if (!handler)
        return;
    if (QWebEngineUrlRequestJob* job = handler->take(request))
        job->fail(QWebEngineUrlRequestJob::RequestFailed);
}

} // namespace mymail
