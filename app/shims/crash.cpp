#include "my-mail/shims/crash.h"

#include <atomic>
#include <cerrno>
#include <climits>
#include <csignal>
#include <cstddef>
#include <cstring>
#include <ctime>
#include <fcntl.h>
#include <unistd.h>

namespace {

constexpr int crashSignals[] = {SIGSEGV, SIGABRT, SIGBUS, SIGILL, SIGFPE, SIGSYS, SIGTRAP};

// The handler can neither allocate nor lock: everything it needs is here before.
char crashPath[PATH_MAX];
struct sigaction before[NSIG];
std::atomic_flag written = ATOMIC_FLAG_INIT;
static_assert(std::atomic<bool>::is_always_lock_free);

// Writes `value` in front of `end`; the start of what it wrote.
char* digits(char* end, unsigned long long value)
{
    do {
        *--end = static_cast<char>('0' + value % 10);
        value /= 10;
    } while (value != 0);
    return end;
}

// Everything called here is async-signal-safe (signal-safety(7)).
void noteCrash(int signal, siginfo_t* info, void*)
{
    const int error = errno;
    if (!written.test_and_set()) {
        const int file = open(crashPath, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC | O_NOFOLLOW, 0600);
        if (file >= 0) {
            char line[48];
            char* const end = line + sizeof line;
            char* start = end;
            *--start = '\n';
            start = digits(start, static_cast<unsigned long long>(time(nullptr)));
            *--start = ' ';
            start = digits(start, static_cast<unsigned long long>(signal));
            // Nothing can be done about a failure any more; a part of a line is not read.
            [[maybe_unused]] const ssize_t ignored
                = write(file, start, static_cast<std::size_t>(end - start));
            close(file);
        }
    }
    sigaction(signal, &before[signal], nullptr);
    // What the processor refused is refused again on return, for the handler that was there. A signal
    // somebody sent, as abort() does, is sent once more.
    // (SI_USER is 0 on Linux and above it on macOS.)
    const bool comesAgain = info->si_code > 0 && info->si_code != SI_USER
        && (signal == SIGSEGV || signal == SIGBUS || signal == SIGILL || signal == SIGFPE);
    if (!comesAgain) {
        struct sigaction ends = {};
        ends.sa_handler = SIG_DFL;
        sigemptyset(&ends.sa_mask);
        sigaction(signal, &ends, nullptr);
        raise(signal);
    }
    errno = error;
}

} // namespace

bool mymail::noteCrashesIn(rust::Slice<const std::uint8_t> path)
{
    if (path.empty() || path.size() >= sizeof crashPath
        || std::memchr(path.data(), 0, path.size()) != nullptr) {
        return false;
    }
    std::memcpy(crashPath, path.data(), path.size());
    crashPath[path.size()] = '\0';
    struct sigaction ours = {};
    ours.sa_sigaction = noteCrash;
    // On the stack Rust sets up for it: the usual one may be what ran out.
    ours.sa_flags = SA_SIGINFO | SA_ONSTACK;
    sigemptyset(&ours.sa_mask);
    bool all = true;
    for (const int signal : crashSignals) {
        // The one before is known before ours can run.
        all = sigaction(signal, nullptr, &before[signal]) == 0
            && sigaction(signal, &ours, nullptr) == 0 && all;
    }
    return all;
}
