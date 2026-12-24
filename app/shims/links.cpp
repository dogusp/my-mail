#include "my-mail/shims/links.h"

#include <QtCore/QCoreApplication>
#include <QtCore/QEvent>
#include <QtCore/QObject>
#include <QtCore/QUrl>
#include <QtGui/QFileOpenEvent>

#include "my-mail/src/bridge/links.cxxqt.h"

namespace {

class Listener final : public QObject
{
public:
    using QObject::QObject;

    bool eventFilter(QObject* watched, QEvent* event) override
    {
        if (event->type() != QEvent::FileOpen || watched != parent())
            return QObject::eventFilter(watched, event);
        // As it was written: whether it is a link to write from is decided in the core.
        linkArrived(QString::fromLatin1(static_cast<QFileOpenEvent*>(event)->url().toEncoded()));
        return true;
    }
};

} // namespace

void mymail::hearLinks()
{
    auto* application = QCoreApplication::instance();
    application->installEventFilter(new Listener(application));
}

void mymail::sendLink(const QString& link)
{
    QFileOpenEvent event{QUrl(link)};
    QCoreApplication::sendEvent(QCoreApplication::instance(), &event);
}
