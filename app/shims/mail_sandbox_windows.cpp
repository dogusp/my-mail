#include "my-mail/shims/mail_sandbox.h"

#include <cstddef>
#include <string>

#include <windows.h>

namespace {

// Closes what it holds.
class Handle final
{
public:
    Handle() = default;
    explicit Handle(HANDLE handle)
        : handle(handle)
    {
    }
    ~Handle()
    {
        if (handle)
            CloseHandle(handle);
    }
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;

    HANDLE get() const { return handle; }
    HANDLE* out() { return &handle; }
    explicit operator bool() const { return handle != nullptr; }

private:
    HANDLE handle = nullptr;
};

// The null SID, which nothing in the system grants anything to.
bool nullSid(SID& sid)
{
    SID_IDENTIFIER_AUTHORITY authority = SECURITY_NULL_SID_AUTHORITY;
    if (!InitializeSid(&sid, &authority, 1))
        return false;
    *GetSidSubAuthority(&sid, 0) = SECURITY_NULL_RID;
    return true;
}

// Our own rights without any: no privileges, every access asked of the null SID as well, and the lowest
// integrity level, below everything the user has.
bool restrictedToken(Handle& token)
{
    Handle own;
    if (!OpenProcessToken(GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT, own.out()))
        return false;
    SID nobody = {};
    if (!nullSid(nobody))
        return false;
    SID_AND_ATTRIBUTES only = {&nobody, 0};
    if (!CreateRestrictedToken(own.get(), DISABLE_MAX_PRIVILEGE, 0, nullptr, 0, nullptr, 1, &only, token.out()))
        return false;
    SID untrusted = {};
    SID_IDENTIFIER_AUTHORITY authority = SECURITY_MANDATORY_LABEL_AUTHORITY;
    if (!InitializeSid(&untrusted, &authority, 1))
        return false;
    *GetSidSubAuthority(&untrusted, 0) = SECURITY_MANDATORY_UNTRUSTED_RID;
    TOKEN_MANDATORY_LABEL label = {};
    label.Label.Sid = &untrusted;
    label.Label.Attributes = SE_GROUP_INTEGRITY;
    return SetTokenInformation(token.get(), TokenIntegrityLevel, &label, sizeof label + GetLengthSid(&untrusted));
}

// What the system says of the process itself, whatever was asked for.
bool isLockedIn(HANDLE process)
{
    Handle token;
    if (!OpenProcessToken(process, TOKEN_QUERY, token.out()) || !IsTokenRestricted(token.get()))
        return false;
    alignas(TOKEN_MANDATORY_LABEL) std::byte buffer[sizeof(TOKEN_MANDATORY_LABEL) + SECURITY_MAX_SID_SIZE];
    DWORD size = 0;
    if (!GetTokenInformation(token.get(), TokenIntegrityLevel, buffer, sizeof buffer, &size))
        return false;
    const PSID level = reinterpret_cast<const TOKEN_MANDATORY_LABEL*>(buffer)->Label.Sid;
    const DWORD last = *GetSidSubAuthorityCount(level) - 1u;
    return *GetSidSubAuthority(level, last) == SECURITY_MANDATORY_UNTRUSTED_RID;
}

} // namespace

// The restricted token and the job the engine starts its page process with. The child is this program,
// suspended: it never runs an instruction.
bool mymail::trySandbox()
{
    std::wstring program(MAX_PATH, L'\0');
    for (;;) {
        const DWORD length = GetModuleFileNameW(nullptr, program.data(), static_cast<DWORD>(program.size()));
        if (length == 0)
            return false;
        if (length < program.size()) {
            program.resize(length);
            break;
        }
        program.resize(program.size() * 2);
    }

    Handle token;
    if (!restrictedToken(token))
        return false;
    // Whatever happens to us, the child goes with the job.
    const Handle job(CreateJobObjectW(nullptr, nullptr));
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits = {};
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    if (!job || !SetInformationJobObject(job.get(), JobObjectExtendedLimitInformation, &limits, sizeof limits))
        return false;

    STARTUPINFOW startup = {};
    startup.cb = sizeof startup;
    PROCESS_INFORMATION made = {};
    if (!CreateProcessAsUserW(token.get(), program.c_str(), nullptr, nullptr, nullptr, FALSE,
            CREATE_SUSPENDED | CREATE_NO_WINDOW, nullptr, nullptr, &startup, &made))
        return false;
    const Handle process(made.hProcess);
    const Handle thread(made.hThread);
    const bool works = AssignProcessToJobObject(job.get(), process.get()) && isLockedIn(process.get());
    TerminateProcess(process.get(), 0);
    WaitForSingleObject(process.get(), INFINITE);
    return works;
}
