#include "my-mail/shims/mail_sandbox.h"

#include <cerrno>
#include <crt_externs.h>
#include <fcntl.h>
#include <spawn.h>
#include <sys/wait.h>
#include <unistd.h>

namespace {

// Runs a program of the system without input or output. Its exit status; -1 when it did not come to one.
int run(const char* const* arguments)
{
    posix_spawn_file_actions_t files;
    if (posix_spawn_file_actions_init(&files) != 0)
        return -1;
    pid_t child = 0;
    const bool started = posix_spawn_file_actions_addopen(&files, STDIN_FILENO, "/dev/null", O_RDONLY, 0) == 0
        && posix_spawn_file_actions_addopen(&files, STDOUT_FILENO, "/dev/null", O_WRONLY, 0) == 0
        && posix_spawn_file_actions_addopen(&files, STDERR_FILENO, "/dev/null", O_WRONLY, 0) == 0
        && posix_spawn(&child, arguments[0], &files, nullptr, const_cast<char* const*>(arguments), *_NSGetEnviron()) == 0;
    posix_spawn_file_actions_destroy(&files);
    if (!started)
        return -1;
    int status = 0;
    while (waitpid(child, &status, 0) < 0) {
        if (errno != EINTR)
            return -1;
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

} // namespace

// Seatbelt, the system's sandbox, which the engine's page process locks itself into. Tried with the
// system's own tool: a child of a program with threads may not call the library itself. A file everybody
// reads must be readable with a profile that allows it and out of reach with one that does not.
bool mymail::trySandbox()
{
    static constexpr const char* open[]
        = {"/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)", "/bin/cat", "/private/etc/hosts", nullptr};
    static constexpr const char* closed[] = {"/usr/bin/sandbox-exec", "-p",
        "(version 1)(allow default)(deny file-read-data (literal \"/private/etc/hosts\"))", "/bin/cat",
        "/private/etc/hosts", nullptr};
    return run(open) == 0 && run(closed) > 0;
}
