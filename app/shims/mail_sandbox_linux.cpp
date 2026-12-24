#include "my-mail/shims/mail_sandbox.h"

#include <cerrno>
#include <csignal>
#include <sched.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

// A user namespace of its own, with the right to give up the file system in it. In Flatpak the engine
// asks Flatpak for a sandbox instead, which it always gets.
bool mymail::trySandbox()
{
    if (access("/.flatpak-info", F_OK) == 0)
        return true;
    // The kernel copies the caller, as `fork` does, into a user namespace of its own. The child has nothing
    // but what follows: no memory is allocated and nothing locked.
    const long child = syscall(SYS_clone, CLONE_NEWUSER | SIGCHLD, nullptr, nullptr, nullptr, 0L);
    if (child < 0)
        return false;
    if (child == 0) {
        // What the engine does next: leave the file system behind. Some systems hand out namespaces
        // without the right to do anything in them.
        _exit(chroot("/proc/self/fdinfo") == 0 ? 0 : 1);
    }
    int status = 0;
    while (waitpid(static_cast<pid_t>(child), &status, 0) < 0) {
        if (errno != EINTR)
            return false;
    }
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}
