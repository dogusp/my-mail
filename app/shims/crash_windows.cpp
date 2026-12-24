#include "my-mail/shims/crash.h"

#include <atomic>
#include <climits>
#include <csignal>
#include <cstddef>
#include <string>

#include <windows.h>

#include <werapi.h>

namespace {

// The code of an abort(), which is no exception: STATUS_FATAL_APP_EXIT, as the system calls it.
constexpr DWORD abortCode = 0x40000015;

// In a crash nothing can be allocated or locked: the file is open before. It is to be deleted when the
// process is over, however it ends; only a crash takes that back.
HANDLE file = INVALID_HANDLE_VALUE;
LPTOP_LEVEL_EXCEPTION_FILTER filterBefore = nullptr;
std::atomic_flag written = ATOMIC_FLAG_INIT;
static_assert(std::atomic<bool>::is_always_lock_free);

bool deleteAtTheEnd(bool whether)
{
    FILE_DISPOSITION_INFO disposition = {};
    disposition.DeleteFile = whether;
    return SetFileInformationByHandle(file, FileDispositionInfo, &disposition, sizeof disposition);
}

// Writes `value` in front of `end`; the start of what it wrote.
char* digits(char* end, unsigned long long value)
{
    do {
        *--end = static_cast<char>('0' + value % 10);
        value /= 10;
    } while (value != 0);
    return end;
}

void note(DWORD code)
{
    if (written.test_and_set())
        return;
    FILETIME now;
    GetSystemTimeAsFileTime(&now);
    const unsigned long long ticks
        = (static_cast<unsigned long long>(now.dwHighDateTime) << 32) | now.dwLowDateTime;
    // Tenths of a microsecond since 1601.
    const unsigned long long seconds = ticks / 10'000'000 - 11'644'473'600;
    char line[48];
    char* const end = line + sizeof line;
    char* start = end;
    *--start = '\n';
    start = digits(start, seconds);
    *--start = ' ';
    start = digits(start, code);
    DWORD done = 0;
    // Nothing can be done about a failure any more; what was not written is deleted.
    if (WriteFile(file, start, static_cast<DWORD>(end - start), &done, nullptr))
        deleteAtTheEnd(false);
}

LONG WINAPI noteCrash(EXCEPTION_POINTERS* what)
{
    note(what->ExceptionRecord->ExceptionCode);
    return filterBefore ? filterBefore(what) : EXCEPTION_CONTINUE_SEARCH;
}

// abort() goes on to end the process when this returns.
void noteAbort(int)
{
    note(abortCode);
}

} // namespace

bool mymail::noteCrashesIn(rust::Slice<const std::uint8_t> path)
{
    if (file != INVALID_HANDLE_VALUE || path.empty() || path.size() > SHRT_MAX)
        return false;
    const auto* text = reinterpret_cast<const char*>(path.data());
    const int size = static_cast<int>(path.size());
    // A name that is not text cannot be converted, and one with a zero in it is another name.
    const int length = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, size, nullptr, 0);
    if (length <= 0)
        return false;
    std::wstring name(static_cast<std::size_t>(length), L'\0');
    MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, text, size, name.data(), length);
    if (name.find(L'\0') != std::wstring::npos)
        return false;
    // It has the rights of its folder, which is the user's alone.
    file = CreateFileW(name.c_str(), GENERIC_WRITE | DELETE, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr,
        OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
    if (file == INVALID_HANDLE_VALUE)
        return false;
    if (!SetEndOfFile(file) || !deleteAtTheEnd(true)) {
        CloseHandle(file);
        file = INVALID_HANDLE_VALUE;
        DeleteFileW(name.c_str());
        return false;
    }
    // Windows writes its report as the user has set it, but without the heap: that is where open messages and
    // tokens are. If it refuses, the note is still made.
    WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP);
    filterBefore = SetUnhandledExceptionFilter(noteCrash);
    return std::signal(SIGABRT, noteAbort) != SIG_ERR;
}
