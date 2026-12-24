// Links the system gives the running application: macOS sends them as events, other systems start my-mail
// again (docs/ARCHITECTURE.md §9.17).
#pragma once

#include <QtCore/QString>

namespace mymail {

// From now on every link that arrives is told to `linkArrived`, on Qt's thread. Call it once, when the
// application object exists and before the event loop runs, which brings the one my-mail was started for.
void hearLinks();

// The same event as the system's. For the tests.
void sendLink(const QString& link);

} // namespace mymail
