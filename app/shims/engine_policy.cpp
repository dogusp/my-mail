#include "my-mail/shims/engine_policy.h"

#include <cxx-qt-lib/qguiapplication.h>
#include <cxx-qt-lib/core/qvector/qvector_QByteArray.h>

#include <QtCore/QDir>
#include <QtCore/QFileInfo>
#include <QtCore/QLibraryInfo>
#include <QtCore/QUrl>
#include <QtGui/QGuiApplication>
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkReply>
#include <QtNetwork/QNetworkRequest>
#include <QtQml/QQmlAbstractUrlInterceptor>
#include <QtQml/QQmlNetworkAccessManagerFactory>

namespace {

// Where a refused URL goes: a scheme nobody handles, so loading it fails at once.
const QUrl refusedUrl()
{
    return QUrl(QStringLiteral("refused:"));
}

// Lets `qrc:` through and refuses everything else: the request is turned into one for a scheme
// no handler knows, which fails at once with `ProtocolUnknownError` and opens no connection.
class RefusingAccessManager final : public QNetworkAccessManager
{
public:
    using QNetworkAccessManager::QNetworkAccessManager;

protected:
    QNetworkReply* createRequest(Operation operation,
                                 const QNetworkRequest& request,
                                 QIODevice* outgoingData) override
    {
        if (request.url().scheme() == QStringLiteral("qrc")) {
            return QNetworkAccessManager::createRequest(operation, request, outgoingData);
        }
        QNetworkRequest refused(request);
        refused.setUrl(refusedUrl());
        return QNetworkAccessManager::createRequest(operation, refused, nullptr);
    }
};

class RefusingFactory final : public QQmlNetworkAccessManagerFactory
{
public:
    QNetworkAccessManager* create(QObject* parent) override
    {
        return new RefusingAccessManager(parent);
    }
};

// Every URL the engine resolves passes here, before anything is loaded: QML, JavaScript and
// qmldir files of imports, and every URL a property is given (`Image.source`,
// `FontLoader.source`, `Loader.source`, images in text). Allowed:
// - `qrc:`, the application's own resources;
// - `image:`, image providers, which Rust backs and which check what they hand out;
// - `file:` only for the QML, JavaScript and qmldir files of Qt's own modules, under Qt's QML
//   directory.
// Everything else (other files, `data:`, `http:`, `https:` ...) becomes `refused:`.
class RefusingInterceptor final : public QQmlAbstractUrlInterceptor
{
public:
    QUrl intercept(const QUrl& url, DataType type) override
    {
        const QString scheme = url.scheme();
        if (scheme == QStringLiteral("qrc") || scheme == QStringLiteral("image")) {
            return url;
        }
        if (url.isLocalFile() && isQtModuleFile(url.toLocalFile(), type)) {
            return url;
        }
        return refusedUrl();
    }

private:
    static bool isQtModuleFile(const QString& path, DataType type)
    {
        const QString qmlDirectory =
            QDir::cleanPath(QLibraryInfo::path(QLibraryInfo::QmlImportsPath)) + QLatin1Char('/');
        const QString clean = QDir::cleanPath(path);
        if (!clean.startsWith(qmlDirectory)) {
            return false;
        }
        const QString name = QFileInfo(clean).fileName();
        switch (type) {
        case QmldirFile:
            return name == QStringLiteral("qmldir");
        case QmlFile:
            return name.endsWith(QStringLiteral(".qml"));
        case JavaScriptFile:
            return name.endsWith(QStringLiteral(".js")) || name.endsWith(QStringLiteral(".mjs"));
        case UrlString:
            return false;
        }
        return false;
    }
};

// The engine owns neither; these live as long as the process.
RefusingFactory refusingFactory;
RefusingInterceptor refusingInterceptor;

} // namespace

namespace mymail {

std::unique_ptr<QGuiApplication> newApplication(const QByteArray& program)
{
    // As cxx-qt-lib makes it, which keeps the words for as long as Qt needs them.
    return rust::cxxqtlib1::qguiapplicationNew(QVector<QByteArray>{program});
}

QStringList allowedImportPaths()
{
    return { QStringLiteral("qrc:/qt/qml"), QLibraryInfo::path(QLibraryInfo::QmlImportsPath) };
}

void secureEngine(QQmlApplicationEngine& engine)
{
    engine.setNetworkAccessManagerFactory(&refusingFactory);
    engine.addUrlInterceptor(&refusingInterceptor);
    // Plugins load next to the qmldir of a module found on these paths (the default plugin
    // path "."), so limiting the import paths limits the plugins too.
    engine.setImportPathList(allowedImportPaths());
}

QString platformName()
{
    return QGuiApplication::platformName();
}

} // namespace mymail
