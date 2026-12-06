#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <cstdint>
#include <cstdio>
#include <mutex>
#include <string>

namespace okm {

inline void write_early_hook_log(const char* tag, const std::string& msg) {
    static std::mutex mu;
    std::lock_guard<std::mutex> lock(mu);

    wchar_t tmp_dir[MAX_PATH]{};
    DWORD n = GetTempPathW(MAX_PATH, tmp_dir);
    if (n == 0 || n >= MAX_PATH) return;

    wchar_t path[MAX_PATH]{};
    std::swprintf(path, MAX_PATH, L"%sokm_hook_%lu.log", tmp_dir, static_cast<unsigned long>(GetCurrentProcessId()));

    HANDLE h = CreateFileW(
        path,
        FILE_APPEND_DATA,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr
    );
    if (h == INVALID_HANDLE_VALUE) return;

    char prefix[96]{};
    std::snprintf(prefix, sizeof(prefix), "[%llu] [%s] ", static_cast<unsigned long long>(GetTickCount64()), tag ? tag : "hook");

    std::string line(prefix);
    line += msg;
    line += "\r\n";

    DWORD written = 0;
    WriteFile(h, line.data(), static_cast<DWORD>(line.size()), &written, nullptr);
    CloseHandle(h);
}

} // namespace okm
