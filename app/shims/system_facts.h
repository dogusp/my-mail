// How the system looks and whether there is a network, as Qt knows it, for the systems without portals
// (docs/ARCHITECTURE.md §9.17). What it means is decided in the core.
#pragma once

#include <cstdint>

namespace mymail {

// Tells the look at once (`tellSystemLook`), the network as soon as the event loop runs
// (`tellSystemNetwork`), and both again at every change, on Qt's thread. Call it once, when the
// application object exists.
void followSystem();

// How many milliseconds apart two clicks are still a double one, as the system has it.
std::int32_t doubleClickInterval();

// Another accent colour (`0xAARRGGBB`) in the application's palette, as when the user chooses one in the
// system. For the tests.
void changeAccent(std::uint32_t accent);

} // namespace mymail
