// Links the system gives the running application: macOS sends them as events, other systems start my-mail
// again (docs/ARCHITECTURE.md §9.17).
#pragma once

#include <QtCore/QString>

namespace mymail {

// From now on every link that arrives is told to `linkArrived`, on Qt's thread. Call it once, when the
// application object exists and before the event loop runs, which brings the one my-mail was started for.
void hearLinks();

// Runs the event loop until a link arrives, for at most so many milliseconds, and gives the link, or nothing. For a start
// that has no window and hands over to a running my-mail. Call it when the application object exists.
QString waitForLink(int longest);

// The same event as the system's, at once, or when the event loop runs. For the tests.
void sendLink(const QString& link);
void postLink(const QString& link);

} // namespace mymail
