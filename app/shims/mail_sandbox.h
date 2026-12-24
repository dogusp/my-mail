// Whether the system lets the engine lock its page process in (docs/ARCHITECTURE.md §7.1). One file per
// system behind this one function.
#pragma once

namespace mymail {

// Tries, in a child process that is over when this returns, the first thing the engine does to lock its
// page process in. False when the system refuses it: the answer comes from the attempt, never from
// the system's name. Waits for that child.
bool trySandbox();

} // namespace mymail
