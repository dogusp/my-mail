#include "my-mail/shims/links.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QEvent>
#include <QtCore/QObject>
#include <QtCore/QTimer>
#include <QtCore/QUrl>
#include <QtGui/QFileOpenEvent>

#include <functional>
#include <utility>

#include "my-mail/src/bridge/links.cxxqt.h"

namespace {

class Listener final : public QObject
{
public:
    Listener(QObject* application, std::function<void(const QString&)> heard)
        : QObject(application), m_heard(std::move(heard))
    {
        application->installEventFilter(this);
    }

    bool eventFilter(QObject* watched, QEvent* event) override
    {
        if (event->type() != QEvent::FileOpen || watched != parent())
            return QObject::eventFilter(watched, event);
        // As it was written: whether it is a link to write from is decided in the core.
        m_heard(QString::fromLatin1(static_cast<QFileOpenEvent*>(event)->url().toEncoded()));
        return true;
    }

private:
    std::function<void(const QString&)> m_heard;
};

} // namespace

void mymail::hearLinks()
{
    new Listener(QCoreApplication::instance(), [](const QString& link) { linkArrived(link); });
}

QString mymail::waitForLink(int longest)
{
    QString arrived;
    const Listener listener(QCoreApplication::instance(), [&arrived](const QString& link) {
        arrived = link;
        QCoreApplication::quit();
    });
    QTimer late;
    late.setSingleShot(true);
    QObject::connect(&late, &QTimer::timeout, QCoreApplication::instance(), &QCoreApplication::quit);
    late.start(longest);
    QCoreApplication::exec();
    return arrived;
}

void mymail::sendLink(const QString& link)
{
    QFileOpenEvent event{QUrl(link)};
    QCoreApplication::sendEvent(QCoreApplication::instance(), &event);
}

void mymail::postLink(const QString& link)
{
    QCoreApplication::postEvent(QCoreApplication::instance(), new QFileOpenEvent{QUrl(link)});
}
