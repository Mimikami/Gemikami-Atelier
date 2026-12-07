#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <string>

namespace okm {

namespace detail_jp {

constexpr UINT kCp932 = 932;
constexpr LCID kLcidJaJp = 0x0411;
constexpr LANGID kLangJaJp = 0x0411;

inline DWORD g_jp_tls_index = TLS_OUT_OF_INDEXES;
inline UINT g_real_acp = 0;
inline LCID g_real_lcid = 0;
inline std::atomic<bool> g_cjk_font_unify{false};

inline void ensure_jp_tls() {
    if (g_jp_tls_index == TLS_OUT_OF_INDEXES) {
        DWORD slot = TlsAlloc();
        if (slot != TLS_OUT_OF_INDEXES) {
            if (InterlockedCompareExchange(reinterpret_cast<volatile LONG*>(&g_jp_tls_index),
                                           static_cast<LONG>(slot),
                                           static_cast<LONG>(TLS_OUT_OF_INDEXES)) != static_cast<LONG>(TLS_OUT_OF_INDEXES)) {
                TlsFree(slot);
            }
        }
    }
}

inline bool is_in_jp_hook() {
    DWORD slot = g_jp_tls_index;
    if (slot == TLS_OUT_OF_INDEXES) return false;
    DWORD err = GetLastError();
    bool in = (TlsGetValue(slot) != nullptr);
    SetLastError(err);
    return in;
}

inline void set_in_jp_hook(bool v) {
    DWORD slot = g_jp_tls_index;
    if (slot == TLS_OUT_OF_INDEXES) return;
    DWORD err = GetLastError();
    TlsSetValue(slot, v ? reinterpret_cast<LPVOID>(static_cast<uintptr_t>(1)) : nullptr);
    SetLastError(err);
}

using GetACP_t = UINT(WINAPI*)();
using GetOEMCP_t = UINT(WINAPI*)();
using GetUserDefaultLCID_t = LCID(WINAPI*)();
using GetSystemDefaultLCID_t = LCID(WINAPI*)();
using GetThreadLocale_t = LCID(WINAPI*)();
using GetUserDefaultLangID_t = LANGID(WINAPI*)();
using GetSystemDefaultLangID_t = LANGID(WINAPI*)();
using GetCPInfo_t = BOOL(WINAPI*)(UINT, LPCPINFO);
using GetCPInfoExA_t = BOOL(WINAPI*)(UINT, DWORD, LPCPINFOEXA);
using GetCPInfoExW_t = BOOL(WINAPI*)(UINT, DWORD, LPCPINFOEXW);
using MultiByteToWideChar_t = int(WINAPI*)(UINT, DWORD, LPCCH, int, LPWSTR, int);
using WideCharToMultiByte_t = int(WINAPI*)(UINT, DWORD, LPCWCH, int, LPSTR, int, LPCCH, LPBOOL);
using IsDBCSLeadByte_t = BOOL(WINAPI*)(BYTE);
using IsDBCSLeadByteEx_t = BOOL(WINAPI*)(UINT, BYTE);
using LCMapStringA_t = int(WINAPI*)(LCID, DWORD, LPCSTR, int, LPSTR, int);
using CreateFontIndirectA_t = HFONT(WINAPI*)(const LOGFONTA*);
using CreateWindowExA_t = HWND(WINAPI*)(DWORD, LPCSTR, LPCSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, LPVOID);
using SetWindowTextA_t = BOOL(WINAPI*)(HWND, LPCSTR);
using DefWindowProcA_t = LRESULT(WINAPI*)(HWND, UINT, WPARAM, LPARAM);
using MessageBoxA_t = int(WINAPI*)(HWND, LPCSTR, LPCSTR, UINT);
using GetCommandLineA_t = LPSTR(WINAPI*)();
using GetModuleFileNameA_t = DWORD(WINAPI*)(HMODULE, LPSTR, DWORD);
using GetCurrentDirectoryA_t = DWORD(WINAPI*)(DWORD, LPSTR);
using GetFullPathNameA_t = DWORD(WINAPI*)(LPCSTR, DWORD, LPSTR, LPSTR*);
using GetFileAttributesA_t = DWORD(WINAPI*)(LPCSTR);
using CreateFileA_t = HANDLE(WINAPI*)(LPCSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE);
using LoadLibraryA_t = HMODULE(WINAPI*)(LPCSTR);
using LoadLibraryExA_t = HMODULE(WINAPI*)(LPCSTR, HANDLE, DWORD);
using FindFirstFileA_t = HANDLE(WINAPI*)(LPCSTR, LPWIN32_FIND_DATAA);
using FindNextFileA_t = BOOL(WINAPI*)(HANDLE, LPWIN32_FIND_DATAA);
using RtlMultiByteToUnicodeN_t = LONG(NTAPI*)(PWCH, ULONG, PULONG, const CHAR*, ULONG);
using RtlMultiByteToUnicodeSize_t = LONG(NTAPI*)(PULONG, const CHAR*, ULONG);
using RtlUnicodeToMultiByteN_t = LONG(NTAPI*)(PCHAR, ULONG, PULONG, PCWCH, ULONG);
using RtlUnicodeToMultiByteSize_t = LONG(NTAPI*)(PULONG, PCWCH, ULONG);
using NtQueryDefaultLocale_t = LONG(NTAPI*)(BOOLEAN, PLCID);
using NtQueryDefaultUILanguage_t = LONG(NTAPI*)(LANGID*);

inline GetACP_t g_orig_GetACP = nullptr;
inline GetOEMCP_t g_orig_GetOEMCP = nullptr;
inline GetUserDefaultLCID_t g_orig_GetUserDefaultLCID = nullptr;
inline GetSystemDefaultLCID_t g_orig_GetSystemDefaultLCID = nullptr;
inline GetThreadLocale_t g_orig_GetThreadLocale = nullptr;
inline GetUserDefaultLangID_t g_orig_GetUserDefaultLangID = nullptr;
inline GetSystemDefaultLangID_t g_orig_GetSystemDefaultLangID = nullptr;
inline GetCPInfo_t g_orig_GetCPInfo = nullptr;
inline GetCPInfoExA_t g_orig_GetCPInfoExA = nullptr;
inline GetCPInfoExW_t g_orig_GetCPInfoExW = nullptr;
inline MultiByteToWideChar_t g_orig_MultiByteToWideChar = nullptr;
inline WideCharToMultiByte_t g_orig_WideCharToMultiByte = nullptr;
inline IsDBCSLeadByte_t g_orig_IsDBCSLeadByte = nullptr;
inline IsDBCSLeadByteEx_t g_orig_IsDBCSLeadByteEx = nullptr;
inline LCMapStringA_t g_orig_LCMapStringA = nullptr;
inline CreateFontIndirectA_t g_orig_CreateFontIndirectA = nullptr;
inline CreateWindowExA_t g_orig_CreateWindowExA = nullptr;
inline SetWindowTextA_t g_orig_SetWindowTextA = nullptr;
inline DefWindowProcA_t g_orig_DefWindowProcA = nullptr;
inline MessageBoxA_t g_orig_MessageBoxA = nullptr;
inline GetCommandLineA_t g_orig_GetCommandLineA = nullptr;
inline GetModuleFileNameA_t g_orig_GetModuleFileNameA = nullptr;
inline RtlMultiByteToUnicodeN_t g_orig_RtlMultiByteToUnicodeN = nullptr;
inline RtlMultiByteToUnicodeSize_t g_orig_RtlMultiByteToUnicodeSize = nullptr;
inline RtlUnicodeToMultiByteN_t g_orig_RtlUnicodeToMultiByteN = nullptr;
inline RtlUnicodeToMultiByteSize_t g_orig_RtlUnicodeToMultiByteSize = nullptr;
inline NtQueryDefaultLocale_t g_orig_NtQueryDefaultLocale = nullptr;
inline NtQueryDefaultUILanguage_t g_orig_NtQueryDefaultUILanguage = nullptr;

// Dedicated IAT original pointers (never mixed with MinHook trampolines)
inline GetCPInfo_t g_iat_orig_GetCPInfo = nullptr;
inline GetCPInfoExA_t g_iat_orig_GetCPInfoExA = nullptr;
inline GetCPInfoExW_t g_iat_orig_GetCPInfoExW = nullptr;
inline MultiByteToWideChar_t g_iat_orig_MultiByteToWideChar = nullptr;
inline WideCharToMultiByte_t g_iat_orig_WideCharToMultiByte = nullptr;
inline IsDBCSLeadByteEx_t g_iat_orig_IsDBCSLeadByteEx = nullptr;
inline LCMapStringA_t g_iat_orig_LCMapStringA = nullptr;
inline CreateFontIndirectA_t g_iat_orig_CreateFontIndirectA = nullptr;
inline CreateWindowExA_t g_iat_orig_CreateWindowExA = nullptr;
inline SetWindowTextA_t g_iat_orig_SetWindowTextA = nullptr;
inline DefWindowProcA_t g_iat_orig_DefWindowProcA = nullptr;
inline MessageBoxA_t g_iat_orig_MessageBoxA = nullptr;

inline bool g_jp_hooks_installed = false;
inline bool g_early_iat_installed = false;

inline void ensure_real_locale() {
    ensure_jp_tls();
    if (g_real_acp == 0) {
        g_real_acp = g_orig_GetACP ? g_orig_GetACP() : GetACP();
    }
    if (g_real_lcid == 0) {
        g_real_lcid = g_orig_GetUserDefaultLCID ? g_orig_GetUserDefaultLCID() : GetUserDefaultLCID();
    }
}

inline UINT remap_cp(UINT cp) {
    if (cp == CP_ACP || cp == CP_OEMCP || cp == CP_THREAD_ACP) {
        return kCp932;
    }
    if (g_real_acp != 0 && g_real_acp != kCp932 && g_real_acp != CP_UTF8 && cp == g_real_acp) {
        return kCp932;
    }
    return cp;
}

inline LCID remap_lcid(LCID lcid) {
    if (lcid == 0 || lcid == LOCALE_USER_DEFAULT || lcid == LOCALE_SYSTEM_DEFAULT) {
        return kLcidJaJp;
    }
    if (g_real_lcid != 0 && g_real_lcid != kLcidJaJp && lcid == g_real_lcid) {
        return kLcidJaJp;
    }
    return lcid;
}

inline UINT WINAPI hook_GetACP() { return kCp932; }
inline UINT WINAPI hook_GetOEMCP() { return kCp932; }
inline LCID WINAPI hook_GetUserDefaultLCID() { return kLcidJaJp; }
inline LCID WINAPI hook_GetSystemDefaultLCID() { return kLcidJaJp; }
inline LCID WINAPI hook_GetThreadLocale() { return kLcidJaJp; }
inline LANGID WINAPI hook_GetUserDefaultLangID() { return kLangJaJp; }
inline LANGID WINAPI hook_GetSystemDefaultLangID() { return kLangJaJp; }

inline BOOL WINAPI hook_GetCPInfo(UINT cp, LPCPINFO lpCPInfo) {
    return g_orig_GetCPInfo ? g_orig_GetCPInfo(remap_cp(cp), lpCPInfo) : FALSE;
}

inline BOOL WINAPI hook_GetCPInfoExA(UINT cp, DWORD dwFlags, LPCPINFOEXA lpCPInfoEx) {
    return g_orig_GetCPInfoExA ? g_orig_GetCPInfoExA(remap_cp(cp), dwFlags, lpCPInfoEx) : FALSE;
}

inline BOOL WINAPI hook_GetCPInfoExW(UINT cp, DWORD dwFlags, LPCPINFOEXW lpCPInfoEx) {
    return g_orig_GetCPInfoExW ? g_orig_GetCPInfoExW(remap_cp(cp), dwFlags, lpCPInfoEx) : FALSE;
}

inline int WINAPI hook_MultiByteToWideChar(
    UINT cp, DWORD flags, LPCCH mb, int cbMb, LPWSTR wc, int cchWc) {
    if (!g_orig_MultiByteToWideChar) return 0;
    if (is_in_jp_hook()) return g_orig_MultiByteToWideChar(cp, flags, mb, cbMb, wc, cchWc);
    set_in_jp_hook(true);
    int rc = g_orig_MultiByteToWideChar(remap_cp(cp), flags, mb, cbMb, wc, cchWc);
    set_in_jp_hook(false);
    return rc;
}

inline int WINAPI hook_WideCharToMultiByte(
    UINT cp, DWORD flags, LPCWCH wc, int cchWc, LPSTR mb, int cbMb, LPCCH defChar, LPBOOL usedDef) {
    if (!g_orig_WideCharToMultiByte) return 0;
    if (is_in_jp_hook()) {
        return g_orig_WideCharToMultiByte(cp, flags, wc, cchWc, mb, cbMb, defChar, usedDef);
    }
    set_in_jp_hook(true);
    int rc = g_orig_WideCharToMultiByte(remap_cp(cp), flags, wc, cchWc, mb, cbMb, defChar, usedDef);
    set_in_jp_hook(false);
    return rc;
}

    inline BOOL WINAPI hook_IsDBCSLeadByte(BYTE testChar) {
    if (g_orig_IsDBCSLeadByteEx) {
        return g_orig_IsDBCSLeadByteEx(kCp932, testChar);
    }
    return IsDBCSLeadByteEx(kCp932, testChar);
}

inline BOOL WINAPI hook_IsDBCSLeadByteEx(UINT cp, BYTE testChar) {
    return g_orig_IsDBCSLeadByteEx ? g_orig_IsDBCSLeadByteEx(remap_cp(cp), testChar) : FALSE;
}

inline int WINAPI hook_LCMapStringA(LCID lcid, DWORD flags, LPCSTR src, int cchSrc, LPSTR dst, int cchDst) {
    return g_orig_LCMapStringA ? g_orig_LCMapStringA(remap_lcid(lcid), flags, src, cchSrc, dst, cchDst) : 0;
}

inline bool is_symbol_or_icon_font_a(const char* face) {
    if (!face || !*face) return false;
    size_t len = std::strlen(face);
    std::string lower(len, '\0');
    for (size_t i = 0; i < len; ++i) {
        char ch = face[i];
        lower[i] = (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + ('a' - 'A')) : ch;
    }
    static constexpr const char* kSkip[] = {
        "symbol", "wingding", "webding", "marlett",
        "fontawesome", "segoe mdl2", "segoe fluent",
    };
    for (const char* pat : kSkip) {
        if (lower.find(pat) != std::string::npos) return true;
    }
    return false;
}

inline bool is_cjk_font_face_a(const char* face) {
    if (!face || !*face) return false;
    size_t len = std::strlen(face);
    std::string lower(len, '\0');
    for (size_t i = 0; i < len; ++i) {
        char ch = face[i];
        lower[i] = (ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + ('a' - 'A')) : ch;
    }
    static constexpr const char* kAsciiCjk[] = {
        "microsoft yahei", "yahei", "simhei", "simsun", "nsimsun",
        "dengxian", "kaiti", "fangsong", "noto sans sc", "source han sans",
    };
    for (const char* pat : kAsciiCjk) {
        if (lower.find(pat) != std::string::npos) return true;
    }
    std::string raw(face, len);
    static constexpr const char* kRawCjk[] = {
        "\xCE\xA2\xC8\xED\xD1\xC5\xBA\xDA", // 微软雅黑 (GBK)
        "\xE5\xBE\xAE\xE8\xBD\xAF\xE9\x9B\x85\xE9\xBB\x91", // 微软雅黑 (UTF-8)
        "\xBA\xDA\xCC\xE5", // 黑体 (GBK)
        "\xE9\xBB\x91\xE4\xBD\x93", // 黑体 (UTF-8)
        "\xCB\xCE\xCC\xE5", // 宋体 (GBK)
        "\xE5\xAE\x8B\xE4\xBD\x93", // 宋体 (UTF-8)
        "\xB5\xC8\xCF\xDF", // 等线 (GBK)
        "\xE7\xAD\x89\xE7\xBA\xBF", // 等线 (UTF-8)
    };
    for (const char* pat : kRawCjk) {
        if (raw.find(pat) != std::string::npos) return true;
    }
    return false;
}

inline HFONT WINAPI hook_CreateFontIndirectA(const LOGFONTA* lplf) {
    if (!g_orig_CreateFontIndirectA) return nullptr;
    if (!lplf) return g_orig_CreateFontIndirectA(lplf);
    if (g_cjk_font_unify.load(std::memory_order_acquire) &&
        lplf->lfCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_a(lplf->lfFaceName)) {
        LOGFONTA copy = *lplf;
        strncpy_s(copy.lfFaceName, LF_FACESIZE, "Microsoft YaHei", _TRUNCATE);
        copy.lfCharSet = GB2312_CHARSET;
        return g_orig_CreateFontIndirectA(&copy);
    }
    if (is_cjk_font_face_a(lplf->lfFaceName)) {
        if (lplf->lfCharSet == SHIFTJIS_CHARSET) {
            LOGFONTA copy = *lplf;
            copy.lfCharSet = GB2312_CHARSET;
            return g_orig_CreateFontIndirectA(&copy);
        }
        return g_orig_CreateFontIndirectA(lplf);
    }
    if (lplf->lfCharSet == DEFAULT_CHARSET || lplf->lfCharSet == GB2312_CHARSET ||
        lplf->lfCharSet == ANSI_CHARSET) {
        LOGFONTA copy = *lplf;
        copy.lfCharSet = SHIFTJIS_CHARSET;
        return g_orig_CreateFontIndirectA(&copy);
    }
    return g_orig_CreateFontIndirectA(lplf);
}

inline std::wstring cp932_to_wide_jp(const char* s) {
    if (!s || !*s) return {};
    auto mb_fn = g_orig_MultiByteToWideChar
        ? g_orig_MultiByteToWideChar
        : (g_iat_orig_MultiByteToWideChar ? g_iat_orig_MultiByteToWideChar : MultiByteToWideChar);
    int len = mb_fn(kCp932, 0, s, -1, nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    mb_fn(kCp932, 0, s, -1, out.data(), len);
    return out;
}

inline std::string wide_to_cp932_jp(const wchar_t* ws, int cch = -1) {
    if (!ws) return {};
    if (cch == 0 || (cch == -1 && *ws == L'\0')) return {};
    auto wc_fn = g_orig_WideCharToMultiByte
        ? g_orig_WideCharToMultiByte
        : (g_iat_orig_WideCharToMultiByte ? g_iat_orig_WideCharToMultiByte : WideCharToMultiByte);
    int len = wc_fn(kCp932, 0, ws, cch, nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    wc_fn(kCp932, 0, ws, cch, out.data(), len, nullptr, nullptr);
    if (cch == -1 && !out.empty() && out.back() == '\0') {
        out.pop_back();
    }
    return out;
}

inline HWND WINAPI hook_CreateWindowExA(
    DWORD dwExStyle, LPCSTR lpClassName, LPCSTR lpWindowName, DWORD dwStyle,
    int X, int Y, int nWidth, int nHeight, HWND hWndParent, HMENU hMenu, HINSTANCE hInstance, LPVOID lpParam) {
    HWND hwnd = g_orig_CreateWindowExA
        ? g_orig_CreateWindowExA(dwExStyle, lpClassName, lpWindowName, dwStyle, X, Y, nWidth, nHeight, hWndParent, hMenu, hInstance, lpParam)
        : nullptr;
    if (hwnd && lpWindowName && *lpWindowName) {
        std::wstring wnd_w = cp932_to_wide_jp(lpWindowName);
        if (!wnd_w.empty()) {
            DefWindowProcW(hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(wnd_w.c_str()));
        }
    }
    return hwnd;
}

inline LRESULT WINAPI def_window_proc_a_impl(DefWindowProcA_t orig_fn, HWND hWnd, UINT Msg, WPARAM wParam, LPARAM lParam) {
    if (Msg == WM_SETTEXT && lParam != 0) {
        const char* s = reinterpret_cast<const char*>(lParam);
        std::wstring w = *s ? cp932_to_wide_jp(s) : std::wstring(L"");
        if (!*s || !w.empty()) {
            return DefWindowProcW(hWnd, WM_SETTEXT, wParam, reinterpret_cast<LPARAM>(w.c_str()));
        }
    }
    if (Msg == WM_NCCREATE && lParam != 0) {
        LRESULT res = orig_fn ? orig_fn(hWnd, Msg, wParam, lParam) : DefWindowProcW(hWnd, Msg, wParam, lParam);
        if (res != 0) {
            auto* cs = reinterpret_cast<const CREATESTRUCTA*>(lParam);
            if (cs && cs->lpszName && *cs->lpszName) {
                std::wstring w = cp932_to_wide_jp(cs->lpszName);
                if (!w.empty()) {
                    DefWindowProcW(hWnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(w.c_str()));
                }
            }
        }
        return res;
    }
    return orig_fn ? orig_fn(hWnd, Msg, wParam, lParam) : DefWindowProcW(hWnd, Msg, wParam, lParam);
}

inline LRESULT WINAPI hook_DefWindowProcA(HWND hWnd, UINT Msg, WPARAM wParam, LPARAM lParam) {
    return def_window_proc_a_impl(g_orig_DefWindowProcA, hWnd, Msg, wParam, lParam);
}

inline BOOL WINAPI hook_SetWindowTextA(HWND hWnd, LPCSTR lpString) {
    if (lpString && IsWindowUnicode(hWnd)) {
        std::wstring w = *lpString ? cp932_to_wide_jp(lpString) : std::wstring(L"");
        if (!*lpString || !w.empty()) return SetWindowTextW(hWnd, w.c_str());
    }
    return g_orig_SetWindowTextA ? g_orig_SetWindowTextA(hWnd, lpString) : FALSE;
}

inline int WINAPI hook_MessageBoxA(HWND hWnd, LPCSTR lpText, LPCSTR lpCaption, UINT uType) {
    std::wstring text_w = lpText ? (*lpText ? cp932_to_wide_jp(lpText) : std::wstring(L"")) : std::wstring{};
    std::wstring cap_w = lpCaption ? (*lpCaption ? cp932_to_wide_jp(lpCaption) : std::wstring(L"")) : std::wstring{};
    bool text_ok = !lpText || !*lpText || !text_w.empty();
    bool cap_ok = !lpCaption || !*lpCaption || !cap_w.empty();
    if (text_ok && cap_ok) {
        return MessageBoxW(hWnd, lpText ? text_w.c_str() : nullptr, lpCaption ? cap_w.c_str() : nullptr, uType);
    }
    return g_orig_MessageBoxA ? g_orig_MessageBoxA(hWnd, lpText, lpCaption, uType) : 0;
}

inline LPSTR WINAPI jp_GetCommandLineA_impl() {
    static std::string cached = wide_to_cp932_jp(GetCommandLineW());
    return const_cast<LPSTR>(cached.c_str());
}

inline DWORD WINAPI jp_GetModuleFileNameA_impl(HMODULE hModule, LPSTR lpFilename, DWORD nSize) {
    if (!lpFilename || nSize == 0) {
        SetLastError(ERROR_INSUFFICIENT_BUFFER);
        return 0;
    }
    std::wstring wbuf(32768, L'\0');
    DWORD wlen = GetModuleFileNameW(hModule, wbuf.data(), static_cast<DWORD>(wbuf.size()));
    if (wlen == 0) return 0;
    std::string mb = wide_to_cp932_jp(wbuf.c_str(), static_cast<int>(wlen));
    if (mb.size() >= nSize) {
        std::memcpy(lpFilename, mb.data(), nSize - 1);
        lpFilename[nSize - 1] = '\0';
        SetLastError(ERROR_INSUFFICIENT_BUFFER);
        return nSize;
    }
    std::memcpy(lpFilename, mb.data(), mb.size());
    lpFilename[mb.size()] = '\0';
    SetLastError(ERROR_SUCCESS);
    return static_cast<DWORD>(mb.size());
}

inline DWORD WINAPI jp_GetCurrentDirectoryA_impl(DWORD nBufferLength, LPSTR lpBuffer) {
    DWORD wlen = GetCurrentDirectoryW(0, nullptr);
    if (wlen == 0) return 0;
    std::wstring wbuf(wlen + 1, L'\0');
    DWORD actual = GetCurrentDirectoryW(static_cast<DWORD>(wbuf.size()), wbuf.data());
    if (actual == 0) return 0;
    std::string mb = wide_to_cp932_jp(wbuf.c_str(), static_cast<int>(actual));
    if (!lpBuffer || nBufferLength <= mb.size()) {
        return static_cast<DWORD>(mb.size() + 1);
    }
    std::memcpy(lpBuffer, mb.data(), mb.size());
    lpBuffer[mb.size()] = '\0';
    return static_cast<DWORD>(mb.size());
}

inline DWORD WINAPI jp_GetFullPathNameA_impl(LPCSTR lpFileName, DWORD nBufferLength, LPSTR lpBuffer, LPSTR* lpFilePart) {
    if (lpFilePart) *lpFilePart = nullptr;
    std::wstring wname = lpFileName ? (*lpFileName ? cp932_to_wide_jp(lpFileName) : std::wstring(L"")) : std::wstring{};
    LPWSTR w_file_part = nullptr;
    DWORD req = GetFullPathNameW(lpFileName ? wname.c_str() : nullptr, 0, nullptr, nullptr);
    if (req == 0) return 0;
    std::wstring wbuf(req + 1, L'\0');
    DWORD actual = GetFullPathNameW(lpFileName ? wname.c_str() : nullptr, static_cast<DWORD>(wbuf.size()), wbuf.data(), &w_file_part);
    if (actual == 0) return 0;
    std::string mb = wide_to_cp932_jp(wbuf.c_str(), static_cast<int>(actual));
    if (!lpBuffer || nBufferLength <= mb.size()) {
        return static_cast<DWORD>(mb.size() + 1);
    }
    std::memcpy(lpBuffer, mb.data(), mb.size());
    lpBuffer[mb.size()] = '\0';
    if (lpFilePart && w_file_part != nullptr) {
        char* last_bs = std::strrchr(lpBuffer, '\\');
        char* last_fs = std::strrchr(lpBuffer, '/');
        char* sep = (last_bs > last_fs) ? last_bs : last_fs;
        *lpFilePart = sep ? (sep + 1) : lpBuffer;
    }
    return static_cast<DWORD>(mb.size());
}

inline DWORD WINAPI jp_GetFileAttributesA_impl(LPCSTR lpFileName) {
    if (!lpFileName) return GetFileAttributesW(nullptr);
    std::wstring w = *lpFileName ? cp932_to_wide_jp(lpFileName) : std::wstring(L"");
    return GetFileAttributesW(w.c_str());
}

inline HANDLE WINAPI jp_CreateFileA_impl(
    LPCSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
    LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
    DWORD dwFlagsAndAttributes, HANDLE hTemplateFile) {
    if (!lpFileName) {
        return CreateFileW(nullptr, dwDesiredAccess, dwShareMode, lpSecurityAttributes,
                           dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile);
    }
    std::wstring w = *lpFileName ? cp932_to_wide_jp(lpFileName) : std::wstring(L"");
    return CreateFileW(w.c_str(), dwDesiredAccess, dwShareMode, lpSecurityAttributes,
                       dwCreationDisposition, dwFlagsAndAttributes, hTemplateFile);
}

inline HMODULE WINAPI jp_LoadLibraryA_impl(LPCSTR lpLibFileName) {
    if (!lpLibFileName) return LoadLibraryW(nullptr);
    std::wstring w = *lpLibFileName ? cp932_to_wide_jp(lpLibFileName) : std::wstring(L"");
    return LoadLibraryW(w.c_str());
}

inline HMODULE WINAPI jp_LoadLibraryExA_impl(LPCSTR lpLibFileName, HANDLE hFile, DWORD dwFlags) {
    if (!lpLibFileName) return LoadLibraryExW(nullptr, hFile, dwFlags);
    std::wstring w = *lpLibFileName ? cp932_to_wide_jp(lpLibFileName) : std::wstring(L"");
    return LoadLibraryExW(w.c_str(), hFile, dwFlags);
}

inline void find_data_w_to_a(const WIN32_FIND_DATAW& wfd, LPWIN32_FIND_DATAA afd) {
    afd->dwFileAttributes = wfd.dwFileAttributes;
    afd->ftCreationTime = wfd.ftCreationTime;
    afd->ftLastAccessTime = wfd.ftLastAccessTime;
    afd->ftLastWriteTime = wfd.ftLastWriteTime;
    afd->nFileSizeHigh = wfd.nFileSizeHigh;
    afd->nFileSizeLow = wfd.nFileSizeLow;
    afd->dwReserved0 = wfd.dwReserved0;
    afd->dwReserved1 = wfd.dwReserved1;
    std::string fn = wide_to_cp932_jp(wfd.cFileName);
    std::size_t fn_copy = fn.size() < (MAX_PATH - 1) ? fn.size() : (MAX_PATH - 1);
    std::memcpy(afd->cFileName, fn.data(), fn_copy);
    afd->cFileName[fn_copy] = '\0';
    std::string alt = wide_to_cp932_jp(wfd.cAlternateFileName);
    std::size_t alt_copy = alt.size() < 13 ? alt.size() : 13;
    std::memcpy(afd->cAlternateFileName, alt.data(), alt_copy);
    afd->cAlternateFileName[alt_copy] = '\0';
}

inline HANDLE WINAPI jp_FindFirstFileA_impl(LPCSTR lpFileName, LPWIN32_FIND_DATAA lpFindFileData) {
    if (!lpFindFileData) return INVALID_HANDLE_VALUE;
    WIN32_FIND_DATAW wfd{};
    std::wstring w = lpFileName ? (*lpFileName ? cp932_to_wide_jp(lpFileName) : std::wstring(L"")) : std::wstring{};
    HANDLE h = FindFirstFileW(lpFileName ? w.c_str() : nullptr, &wfd);
    if (h != INVALID_HANDLE_VALUE) {
        find_data_w_to_a(wfd, lpFindFileData);
    }
    return h;
}

inline BOOL WINAPI jp_FindNextFileA_impl(HANDLE hFindFile, LPWIN32_FIND_DATAA lpFindFileData) {
    if (!lpFindFileData) return FALSE;
    WIN32_FIND_DATAW wfd{};
    BOOL ok = FindNextFileW(hFindFile, &wfd);
    if (ok) {
        find_data_w_to_a(wfd, lpFindFileData);
    }
    return ok;
}

inline LONG NTAPI hook_RtlMultiByteToUnicodeN(
    PWCH UnicodeString, ULONG MaxBytesInUnicodeString, PULONG BytesInUnicodeString,
    const CHAR* MultiByteString, ULONG BytesInMultiByteString) {
    if (is_in_jp_hook()) {
        return g_orig_RtlMultiByteToUnicodeN
            ? g_orig_RtlMultiByteToUnicodeN(UnicodeString, MaxBytesInUnicodeString, BytesInUnicodeString, MultiByteString, BytesInMultiByteString)
            : 0;
    }
    if (!MultiByteString || BytesInMultiByteString == 0) {
        if (BytesInUnicodeString) *BytesInUnicodeString = 0;
        return 0;
    }
    DWORD saved_err = GetLastError();
    set_in_jp_hook(true);
    auto mb_fn = g_orig_MultiByteToWideChar
        ? g_orig_MultiByteToWideChar
        : (g_iat_orig_MultiByteToWideChar ? g_iat_orig_MultiByteToWideChar : MultiByteToWideChar);
    int wchars_needed = mb_fn(kCp932, 0, MultiByteString, static_cast<int>(BytesInMultiByteString), nullptr, 0);
    ULONG out_bytes = 0;
    if (wchars_needed > 0 && UnicodeString && MaxBytesInUnicodeString >= sizeof(WCHAR)) {
        ULONG max_wchars = MaxBytesInUnicodeString / sizeof(WCHAR);
        if (static_cast<ULONG>(wchars_needed) <= max_wchars) {
            int written = mb_fn(kCp932, 0, MultiByteString, static_cast<int>(BytesInMultiByteString),
                                UnicodeString, static_cast<int>(max_wchars));
            out_bytes = (written > 0) ? static_cast<ULONG>(written) * sizeof(WCHAR) : 0;
        } else {
            std::wstring tmp(static_cast<size_t>(wchars_needed), L'\0');
            int written = mb_fn(kCp932, 0, MultiByteString, static_cast<int>(BytesInMultiByteString),
                                tmp.data(), wchars_needed);
            ULONG copy_wchars = (written > 0 && static_cast<ULONG>(written) < max_wchars)
                ? static_cast<ULONG>(written)
                : max_wchars;
            std::memcpy(UnicodeString, tmp.data(), copy_wchars * sizeof(WCHAR));
            out_bytes = copy_wchars * sizeof(WCHAR);
        }
    }
    if (BytesInUnicodeString) *BytesInUnicodeString = out_bytes;
    set_in_jp_hook(false);
    SetLastError(saved_err);
    return 0;
}

inline LONG NTAPI hook_RtlMultiByteToUnicodeSize(
    PULONG BytesInUnicodeString, const CHAR* MultiByteString, ULONG BytesInMultiByteString) {
    if (is_in_jp_hook()) {
        return g_orig_RtlMultiByteToUnicodeSize
            ? g_orig_RtlMultiByteToUnicodeSize(BytesInUnicodeString, MultiByteString, BytesInMultiByteString)
            : 0;
    }
    if (!MultiByteString || BytesInMultiByteString == 0) {
        if (BytesInUnicodeString) *BytesInUnicodeString = 0;
        return 0;
    }
    DWORD saved_err = GetLastError();
    set_in_jp_hook(true);
    auto mb_fn = g_orig_MultiByteToWideChar
        ? g_orig_MultiByteToWideChar
        : (g_iat_orig_MultiByteToWideChar ? g_iat_orig_MultiByteToWideChar : MultiByteToWideChar);
    int wchars_needed = mb_fn(kCp932, 0, MultiByteString, static_cast<int>(BytesInMultiByteString), nullptr, 0);
    if (BytesInUnicodeString) {
        *BytesInUnicodeString = (wchars_needed > 0) ? static_cast<ULONG>(wchars_needed) * sizeof(WCHAR) : 0;
    }
    set_in_jp_hook(false);
    SetLastError(saved_err);
    return 0;
}

inline LONG NTAPI hook_RtlUnicodeToMultiByteN(
    PCHAR MultiByteString, ULONG MaxBytesInMultiByteString, PULONG BytesInMultiByteString,
    PCWCH UnicodeString, ULONG BytesInUnicodeString) {
    if (is_in_jp_hook()) {
        return g_orig_RtlUnicodeToMultiByteN
            ? g_orig_RtlUnicodeToMultiByteN(MultiByteString, MaxBytesInMultiByteString, BytesInMultiByteString, UnicodeString, BytesInUnicodeString)
            : 0;
    }
    ULONG wchars = BytesInUnicodeString / sizeof(WCHAR);
    if (!UnicodeString || wchars == 0) {
        if (BytesInMultiByteString) *BytesInMultiByteString = 0;
        return 0;
    }
    DWORD saved_err = GetLastError();
    set_in_jp_hook(true);
    auto wc_fn = g_orig_WideCharToMultiByte
        ? g_orig_WideCharToMultiByte
        : (g_iat_orig_WideCharToMultiByte ? g_iat_orig_WideCharToMultiByte : WideCharToMultiByte);
    int bytes_needed = wc_fn(kCp932, 0, UnicodeString, static_cast<int>(wchars), nullptr, 0, nullptr, nullptr);
    ULONG out_bytes = 0;
    if (bytes_needed > 0 && MultiByteString && MaxBytesInMultiByteString > 0) {
        if (static_cast<ULONG>(bytes_needed) <= MaxBytesInMultiByteString) {
            int written = wc_fn(kCp932, 0, UnicodeString, static_cast<int>(wchars),
                                MultiByteString, static_cast<int>(MaxBytesInMultiByteString), nullptr, nullptr);
            out_bytes = (written > 0) ? static_cast<ULONG>(written) : 0;
        } else {
            std::string tmp(static_cast<size_t>(bytes_needed), '\0');
            int written = wc_fn(kCp932, 0, UnicodeString, static_cast<int>(wchars),
                                tmp.data(), bytes_needed, nullptr, nullptr);
            ULONG copy_bytes = (written > 0 && static_cast<ULONG>(written) < MaxBytesInMultiByteString)
                ? static_cast<ULONG>(written)
                : MaxBytesInMultiByteString;
            std::memcpy(MultiByteString, tmp.data(), copy_bytes);
            out_bytes = copy_bytes;
        }
    }
    if (BytesInMultiByteString) *BytesInMultiByteString = out_bytes;
    set_in_jp_hook(false);
    SetLastError(saved_err);
    return 0;
}

inline LONG NTAPI hook_RtlUnicodeToMultiByteSize(
    PULONG BytesInMultiByteString, PCWCH UnicodeString, ULONG BytesInUnicodeString) {
    if (is_in_jp_hook()) {
        return g_orig_RtlUnicodeToMultiByteSize
            ? g_orig_RtlUnicodeToMultiByteSize(BytesInMultiByteString, UnicodeString, BytesInUnicodeString)
            : 0;
    }
    ULONG wchars = BytesInUnicodeString / sizeof(WCHAR);
    if (!UnicodeString || wchars == 0) {
        if (BytesInMultiByteString) *BytesInMultiByteString = 0;
        return 0;
    }
    DWORD saved_err = GetLastError();
    set_in_jp_hook(true);
    auto wc_fn = g_orig_WideCharToMultiByte
        ? g_orig_WideCharToMultiByte
        : (g_iat_orig_WideCharToMultiByte ? g_iat_orig_WideCharToMultiByte : WideCharToMultiByte);
    int bytes_needed = wc_fn(kCp932, 0, UnicodeString, static_cast<int>(wchars), nullptr, 0, nullptr, nullptr);
    if (BytesInMultiByteString) {
        *BytesInMultiByteString = (bytes_needed > 0) ? static_cast<ULONG>(bytes_needed) : 0;
    }
    set_in_jp_hook(false);
    SetLastError(saved_err);
    return 0;
}

inline LONG NTAPI hook_NtQueryDefaultLocale(BOOLEAN /*UserProfile*/, PLCID DefaultLocaleId) {
    if (DefaultLocaleId) *DefaultLocaleId = kLcidJaJp;
    return 0;
}

inline LONG NTAPI hook_NtQueryDefaultUILanguage(LANGID* DefaultUILanguageId) {
    if (DefaultUILanguageId) *DefaultUILanguageId = kLangJaJp;
    return 0;
}

// Dedicated IAT detour wrappers using g_iat_orig_* (never MinHook trampolines)
inline UINT WINAPI iat_GetACP() { return kCp932; }
inline UINT WINAPI iat_GetOEMCP() { return kCp932; }
inline LCID WINAPI iat_GetUserDefaultLCID() { return kLcidJaJp; }
inline LCID WINAPI iat_GetSystemDefaultLCID() { return kLcidJaJp; }
inline LCID WINAPI iat_GetThreadLocale() { return kLcidJaJp; }
inline LANGID WINAPI iat_GetUserDefaultLangID() { return kLangJaJp; }
inline LANGID WINAPI iat_GetSystemDefaultLangID() { return kLangJaJp; }

inline BOOL WINAPI iat_GetCPInfo(UINT cp, LPCPINFO lpCPInfo) {
    return g_iat_orig_GetCPInfo ? g_iat_orig_GetCPInfo(remap_cp(cp), lpCPInfo) : FALSE;
}
inline BOOL WINAPI iat_GetCPInfoExA(UINT cp, DWORD dwFlags, LPCPINFOEXA lpCPInfoEx) {
    return g_iat_orig_GetCPInfoExA ? g_iat_orig_GetCPInfoExA(remap_cp(cp), dwFlags, lpCPInfoEx) : FALSE;
}
inline BOOL WINAPI iat_GetCPInfoExW(UINT cp, DWORD dwFlags, LPCPINFOEXW lpCPInfoEx) {
    return g_iat_orig_GetCPInfoExW ? g_iat_orig_GetCPInfoExW(remap_cp(cp), dwFlags, lpCPInfoEx) : FALSE;
}
inline int WINAPI iat_MultiByteToWideChar(UINT cp, DWORD flags, LPCCH mb, int cbMb, LPWSTR wc, int cchWc) {
    if (!g_iat_orig_MultiByteToWideChar) return 0;
    return g_iat_orig_MultiByteToWideChar(remap_cp(cp), flags, mb, cbMb, wc, cchWc);
}
inline int WINAPI iat_WideCharToMultiByte(UINT cp, DWORD flags, LPCWCH wc, int cchWc, LPSTR mb, int cbMb, LPCCH defChar, LPBOOL usedDef) {
    if (!g_iat_orig_WideCharToMultiByte) return 0;
    return g_iat_orig_WideCharToMultiByte(remap_cp(cp), flags, wc, cchWc, mb, cbMb, defChar, usedDef);
}
inline BOOL WINAPI iat_IsDBCSLeadByte(BYTE testChar) {
    if (g_iat_orig_IsDBCSLeadByteEx) return g_iat_orig_IsDBCSLeadByteEx(kCp932, testChar);
    return IsDBCSLeadByteEx(kCp932, testChar);
}
inline BOOL WINAPI iat_IsDBCSLeadByteEx(UINT cp, BYTE testChar) {
    return g_iat_orig_IsDBCSLeadByteEx ? g_iat_orig_IsDBCSLeadByteEx(remap_cp(cp), testChar) : FALSE;
}
inline int WINAPI iat_LCMapStringA(LCID lcid, DWORD flags, LPCSTR src, int cchSrc, LPSTR dst, int cchDst) {
    return g_iat_orig_LCMapStringA ? g_iat_orig_LCMapStringA(remap_lcid(lcid), flags, src, cchSrc, dst, cchDst) : 0;
}
inline HFONT WINAPI iat_CreateFontIndirectA(const LOGFONTA* lplf) {
    if (!g_iat_orig_CreateFontIndirectA) return nullptr;
    if (!lplf) return g_iat_orig_CreateFontIndirectA(lplf);
    if (g_cjk_font_unify.load(std::memory_order_acquire) &&
        lplf->lfCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_a(lplf->lfFaceName)) {
        LOGFONTA copy = *lplf;
        strncpy_s(copy.lfFaceName, LF_FACESIZE, "Microsoft YaHei", _TRUNCATE);
        copy.lfCharSet = GB2312_CHARSET;
        return g_iat_orig_CreateFontIndirectA(&copy);
    }
    if (is_cjk_font_face_a(lplf->lfFaceName)) {
        if (lplf->lfCharSet == SHIFTJIS_CHARSET) {
            LOGFONTA copy = *lplf;
            copy.lfCharSet = GB2312_CHARSET;
            return g_iat_orig_CreateFontIndirectA(&copy);
        }
        return g_iat_orig_CreateFontIndirectA(lplf);
    }
    if (lplf->lfCharSet == DEFAULT_CHARSET || lplf->lfCharSet == GB2312_CHARSET || lplf->lfCharSet == ANSI_CHARSET) {
        LOGFONTA copy = *lplf;
        copy.lfCharSet = SHIFTJIS_CHARSET;
        return g_iat_orig_CreateFontIndirectA(&copy);
    }
    return g_iat_orig_CreateFontIndirectA(lplf);
}
inline HWND WINAPI iat_CreateWindowExA(
    DWORD dwExStyle, LPCSTR lpClassName, LPCSTR lpWindowName, DWORD dwStyle,
    int X, int Y, int nWidth, int nHeight, HWND hWndParent, HMENU hMenu, HINSTANCE hInstance, LPVOID lpParam) {
    HWND hwnd = g_iat_orig_CreateWindowExA
        ? g_iat_orig_CreateWindowExA(dwExStyle, lpClassName, lpWindowName, dwStyle, X, Y, nWidth, nHeight, hWndParent, hMenu, hInstance, lpParam)
        : nullptr;
    if (hwnd && lpWindowName && *lpWindowName) {
        std::wstring wnd_w = cp932_to_wide_jp(lpWindowName);
        if (!wnd_w.empty()) {
            DefWindowProcW(hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(wnd_w.c_str()));
        }
    }
    return hwnd;
}
inline BOOL WINAPI iat_SetWindowTextA(HWND hWnd, LPCSTR lpString) {
    if (lpString && IsWindowUnicode(hWnd)) {
        std::wstring w = *lpString ? cp932_to_wide_jp(lpString) : std::wstring(L"");
        if (!*lpString || !w.empty()) return SetWindowTextW(hWnd, w.c_str());
    }
    return g_iat_orig_SetWindowTextA ? g_iat_orig_SetWindowTextA(hWnd, lpString) : FALSE;
}
inline LRESULT WINAPI iat_DefWindowProcA(HWND hWnd, UINT Msg, WPARAM wParam, LPARAM lParam) {
    return def_window_proc_a_impl(g_iat_orig_DefWindowProcA, hWnd, Msg, wParam, lParam);
}
inline int WINAPI iat_MessageBoxA(HWND hWnd, LPCSTR lpText, LPCSTR lpCaption, UINT uType) {
    std::wstring text_w = lpText ? (*lpText ? cp932_to_wide_jp(lpText) : std::wstring(L"")) : std::wstring{};
    std::wstring cap_w = lpCaption ? (*lpCaption ? cp932_to_wide_jp(lpCaption) : std::wstring(L"")) : std::wstring{};
    bool text_ok = !lpText || !*lpText || !text_w.empty();
    bool cap_ok = !lpCaption || !*lpCaption || !cap_w.empty();
    if (text_ok && cap_ok) {
        return MessageBoxW(hWnd, lpText ? text_w.c_str() : nullptr, lpCaption ? cap_w.c_str() : nullptr, uType);
    }
    return g_iat_orig_MessageBoxA ? g_iat_orig_MessageBoxA(hWnd, lpText, lpCaption, uType) : 0;
}

inline bool hook_mod_api(const wchar_t* mod_primary, const wchar_t* mod_fallback, const char* name, LPVOID detour, LPVOID* orig) {
    MH_STATUS st = MH_CreateHookApi(mod_primary, name, detour, orig);
    if (st != MH_OK && mod_fallback != nullptr) {
        st = MH_CreateHookApi(mod_fallback, name, detour, orig);
    }
    return st == MH_OK || st == MH_ERROR_ALREADY_CREATED;
}

} // namespace detail_jp

inline int install_early_exe_jp_iat_hooks() {
    if (detail_jp::g_early_iat_installed) return 0;
    detail_jp::ensure_real_locale();

    HMODULE exe_mod = GetModuleHandleW(nullptr);
    if (!exe_mod) return 0;

    auto* base = reinterpret_cast<const uint8_t*>(exe_mod);
    auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return 0;
    if (dos->e_lfanew <= 0 || static_cast<uint32_t>(dos->e_lfanew) >= 0x1000000u) return 0;

    auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return 0;
    const uint32_t img_size = nt->OptionalHeader.SizeOfImage;
    if (img_size < sizeof(IMAGE_NT_HEADERS)) return 0;

    const IMAGE_DATA_DIRECTORY& imp_dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (imp_dir.VirtualAddress == 0 || imp_dir.Size == 0 || imp_dir.VirtualAddress >= img_size) {
        return 0;
    }

    struct IatEntry {
        const char* name;
        void* detour;
        void** orig_slot;
    };
    const IatEntry entries[] = {
        {"GetACP", reinterpret_cast<void*>(&detail_jp::iat_GetACP), nullptr},
        {"GetOEMCP", reinterpret_cast<void*>(&detail_jp::iat_GetOEMCP), nullptr},
        {"GetUserDefaultLCID", reinterpret_cast<void*>(&detail_jp::iat_GetUserDefaultLCID), nullptr},
        {"GetSystemDefaultLCID", reinterpret_cast<void*>(&detail_jp::iat_GetSystemDefaultLCID), nullptr},
        {"GetThreadLocale", reinterpret_cast<void*>(&detail_jp::iat_GetThreadLocale), nullptr},
        {"GetUserDefaultLangID", reinterpret_cast<void*>(&detail_jp::iat_GetUserDefaultLangID), nullptr},
        {"GetSystemDefaultLangID", reinterpret_cast<void*>(&detail_jp::iat_GetSystemDefaultLangID), nullptr},
        {"GetCPInfo", reinterpret_cast<void*>(&detail_jp::iat_GetCPInfo), reinterpret_cast<void**>(&detail_jp::g_iat_orig_GetCPInfo)},
        {"GetCPInfoExA", reinterpret_cast<void*>(&detail_jp::iat_GetCPInfoExA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_GetCPInfoExA)},
        {"GetCPInfoExW", reinterpret_cast<void*>(&detail_jp::iat_GetCPInfoExW), reinterpret_cast<void**>(&detail_jp::g_iat_orig_GetCPInfoExW)},
        {"MultiByteToWideChar", reinterpret_cast<void*>(&detail_jp::iat_MultiByteToWideChar), reinterpret_cast<void**>(&detail_jp::g_iat_orig_MultiByteToWideChar)},
        {"WideCharToMultiByte", reinterpret_cast<void*>(&detail_jp::iat_WideCharToMultiByte), reinterpret_cast<void**>(&detail_jp::g_iat_orig_WideCharToMultiByte)},
        {"IsDBCSLeadByte", reinterpret_cast<void*>(&detail_jp::iat_IsDBCSLeadByte), nullptr},
        {"IsDBCSLeadByteEx", reinterpret_cast<void*>(&detail_jp::iat_IsDBCSLeadByteEx), reinterpret_cast<void**>(&detail_jp::g_iat_orig_IsDBCSLeadByteEx)},
        {"LCMapStringA", reinterpret_cast<void*>(&detail_jp::iat_LCMapStringA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_LCMapStringA)},
        {"CreateFontIndirectA", reinterpret_cast<void*>(&detail_jp::iat_CreateFontIndirectA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_CreateFontIndirectA)},
        {"CreateWindowExA", reinterpret_cast<void*>(&detail_jp::iat_CreateWindowExA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_CreateWindowExA)},
        {"SetWindowTextA", reinterpret_cast<void*>(&detail_jp::iat_SetWindowTextA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_SetWindowTextA)},
        {"DefWindowProcA", reinterpret_cast<void*>(&detail_jp::iat_DefWindowProcA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_DefWindowProcA)},
        {"MessageBoxA", reinterpret_cast<void*>(&detail_jp::iat_MessageBoxA), reinterpret_cast<void**>(&detail_jp::g_iat_orig_MessageBoxA)},
        {"GetCommandLineA", reinterpret_cast<void*>(&detail_jp::jp_GetCommandLineA_impl), nullptr},
        {"GetModuleFileNameA", reinterpret_cast<void*>(&detail_jp::jp_GetModuleFileNameA_impl), nullptr},
        {"GetCurrentDirectoryA", reinterpret_cast<void*>(&detail_jp::jp_GetCurrentDirectoryA_impl), nullptr},
        {"GetFullPathNameA", reinterpret_cast<void*>(&detail_jp::jp_GetFullPathNameA_impl), nullptr},
        {"GetFileAttributesA", reinterpret_cast<void*>(&detail_jp::jp_GetFileAttributesA_impl), nullptr},
        {"CreateFileA", reinterpret_cast<void*>(&detail_jp::jp_CreateFileA_impl), nullptr},
        {"LoadLibraryA", reinterpret_cast<void*>(&detail_jp::jp_LoadLibraryA_impl), nullptr},
        {"LoadLibraryExA", reinterpret_cast<void*>(&detail_jp::jp_LoadLibraryExA_impl), nullptr},
        {"FindFirstFileA", reinterpret_cast<void*>(&detail_jp::jp_FindFirstFileA_impl), nullptr},
        {"FindNextFileA", reinterpret_cast<void*>(&detail_jp::jp_FindNextFileA_impl), nullptr},
    };

    int patched = 0;
    auto* desc = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + imp_dir.VirtualAddress);
    while (reinterpret_cast<const uint8_t*>(desc + 1) <= base + img_size && desc->Name != 0) {
        if (desc->OriginalFirstThunk != 0 && desc->FirstThunk != 0 &&
            desc->OriginalFirstThunk < img_size && desc->FirstThunk < img_size) {
            auto* orig_thunk = reinterpret_cast<const IMAGE_THUNK_DATA*>(base + desc->OriginalFirstThunk);
            auto* iat_thunk = reinterpret_cast<IMAGE_THUNK_DATA*>(const_cast<uint8_t*>(base) + desc->FirstThunk);
            while (reinterpret_cast<const uint8_t*>(orig_thunk + 1) <= base + img_size &&
                   reinterpret_cast<const uint8_t*>(iat_thunk + 1) <= base + img_size &&
                   orig_thunk->u1.AddressOfData != 0) {
                if (!IMAGE_SNAP_BY_ORDINAL(orig_thunk->u1.Ordinal) &&
                    orig_thunk->u1.AddressOfData < img_size) {
                    auto* imp_name = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(base + orig_thunk->u1.AddressOfData);
                    const char* fn_name = reinterpret_cast<const char*>(imp_name->Name);
                    for (const auto& entry : entries) {
                        if (std::strcmp(fn_name, entry.name) == 0) {
                            DWORD old_prot = 0;
                            if (VirtualProtect(&iat_thunk->u1.Function, sizeof(iat_thunk->u1.Function), PAGE_READWRITE, &old_prot)) {
                                if (entry.orig_slot && *entry.orig_slot == nullptr) {
                                    *entry.orig_slot = reinterpret_cast<void*>(static_cast<uintptr_t>(iat_thunk->u1.Function));
                                }
                                iat_thunk->u1.Function = reinterpret_cast<ULONG_PTR>(entry.detour);
                                VirtualProtect(&iat_thunk->u1.Function, sizeof(iat_thunk->u1.Function), old_prot, &old_prot);
                                ++patched;
                            }
                            break;
                        }
                    }
                }
                ++orig_thunk;
                ++iat_thunk;
            }
        }
        ++desc;
    }

    detail_jp::g_early_iat_installed = true;
    return patched;
}

inline bool install_jp_locale_hooks(std::string* summary_out = nullptr) {
    if (detail_jp::g_jp_hooks_installed) {
        if (summary_out) *summary_out = "JP locale hooks already active";
        return true;
    }

    detail_jp::ensure_real_locale();

    MH_STATUS init = MH_Initialize();
    if (init != MH_OK && init != MH_ERROR_ALREADY_INITIALIZED) {
        if (summary_out) *summary_out = "MH_Initialize failed for JP locale";
        return false;
    }

    // Ensure gdi32.dll is loaded if the process hasn't imported it yet
    if (!GetModuleHandleW(L"gdi32.dll")) {
        LoadLibraryW(L"gdi32.dll");
    }

    int ok_count = 0;
    auto reg = [&](const wchar_t* m1, const wchar_t* m2, const char* name, LPVOID detour, LPVOID* orig) {
        if (detail_jp::hook_mod_api(m1, m2, name, detour, orig)) {
            ++ok_count;
        }
    };

    reg(L"kernelbase", L"kernel32", "GetACP", reinterpret_cast<LPVOID>(&detail_jp::hook_GetACP), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetACP));
    reg(L"kernelbase", L"kernel32", "GetOEMCP", reinterpret_cast<LPVOID>(&detail_jp::hook_GetOEMCP), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetOEMCP));
    reg(L"kernelbase", L"kernel32", "GetUserDefaultLCID", reinterpret_cast<LPVOID>(&detail_jp::hook_GetUserDefaultLCID), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetUserDefaultLCID));
    reg(L"kernelbase", L"kernel32", "GetSystemDefaultLCID", reinterpret_cast<LPVOID>(&detail_jp::hook_GetSystemDefaultLCID), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetSystemDefaultLCID));
    reg(L"kernelbase", L"kernel32", "GetThreadLocale", reinterpret_cast<LPVOID>(&detail_jp::hook_GetThreadLocale), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetThreadLocale));
    reg(L"kernelbase", L"kernel32", "GetUserDefaultLangID", reinterpret_cast<LPVOID>(&detail_jp::hook_GetUserDefaultLangID), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetUserDefaultLangID));
    reg(L"kernelbase", L"kernel32", "GetSystemDefaultLangID", reinterpret_cast<LPVOID>(&detail_jp::hook_GetSystemDefaultLangID), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetSystemDefaultLangID));
    reg(L"kernelbase", L"kernel32", "GetCPInfo", reinterpret_cast<LPVOID>(&detail_jp::hook_GetCPInfo), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetCPInfo));
    reg(L"kernel32", L"kernelbase", "GetCPInfoExA", reinterpret_cast<LPVOID>(&detail_jp::hook_GetCPInfoExA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetCPInfoExA));
    reg(L"kernelbase", L"kernel32", "GetCPInfoExW", reinterpret_cast<LPVOID>(&detail_jp::hook_GetCPInfoExW), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetCPInfoExW));
    reg(L"kernelbase", L"kernel32", "MultiByteToWideChar", reinterpret_cast<LPVOID>(&detail_jp::hook_MultiByteToWideChar), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_MultiByteToWideChar));
    reg(L"kernelbase", L"kernel32", "WideCharToMultiByte", reinterpret_cast<LPVOID>(&detail_jp::hook_WideCharToMultiByte), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_WideCharToMultiByte));
    reg(L"kernelbase", L"kernel32", "IsDBCSLeadByte", reinterpret_cast<LPVOID>(&detail_jp::hook_IsDBCSLeadByte), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_IsDBCSLeadByte));
    reg(L"kernelbase", L"kernel32", "IsDBCSLeadByteEx", reinterpret_cast<LPVOID>(&detail_jp::hook_IsDBCSLeadByteEx), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_IsDBCSLeadByteEx));
    reg(L"kernelbase", L"kernel32", "LCMapStringA", reinterpret_cast<LPVOID>(&detail_jp::hook_LCMapStringA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_LCMapStringA));
    reg(L"gdi32", nullptr, "CreateFontIndirectA", reinterpret_cast<LPVOID>(&detail_jp::hook_CreateFontIndirectA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_CreateFontIndirectA));
    if (!GetModuleHandleW(L"user32.dll")) {
        LoadLibraryW(L"user32.dll");
    }
    reg(L"user32", nullptr, "CreateWindowExA", reinterpret_cast<LPVOID>(&detail_jp::hook_CreateWindowExA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_CreateWindowExA));
    reg(L"user32", nullptr, "SetWindowTextA", reinterpret_cast<LPVOID>(&detail_jp::hook_SetWindowTextA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_SetWindowTextA));
    reg(L"user32", nullptr, "DefWindowProcA", reinterpret_cast<LPVOID>(&detail_jp::hook_DefWindowProcA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_DefWindowProcA));
    reg(L"user32", nullptr, "MessageBoxA", reinterpret_cast<LPVOID>(&detail_jp::hook_MessageBoxA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_MessageBoxA));
    reg(L"kernelbase", L"kernel32", "GetCommandLineA", reinterpret_cast<LPVOID>(&detail_jp::jp_GetCommandLineA_impl), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetCommandLineA));
    reg(L"kernelbase", L"kernel32", "GetModuleFileNameA", reinterpret_cast<LPVOID>(&detail_jp::jp_GetModuleFileNameA_impl), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_GetModuleFileNameA));
    reg(L"ntdll", nullptr, "RtlMultiByteToUnicodeN", reinterpret_cast<LPVOID>(&detail_jp::hook_RtlMultiByteToUnicodeN), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_RtlMultiByteToUnicodeN));
    reg(L"ntdll", nullptr, "RtlMultiByteToUnicodeSize", reinterpret_cast<LPVOID>(&detail_jp::hook_RtlMultiByteToUnicodeSize), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_RtlMultiByteToUnicodeSize));
    reg(L"ntdll", nullptr, "RtlUnicodeToMultiByteN", reinterpret_cast<LPVOID>(&detail_jp::hook_RtlUnicodeToMultiByteN), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_RtlUnicodeToMultiByteN));
    reg(L"ntdll", nullptr, "RtlUnicodeToMultiByteSize", reinterpret_cast<LPVOID>(&detail_jp::hook_RtlUnicodeToMultiByteSize), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_RtlUnicodeToMultiByteSize));
    reg(L"ntdll", nullptr, "NtQueryDefaultLocale", reinterpret_cast<LPVOID>(&detail_jp::hook_NtQueryDefaultLocale), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_NtQueryDefaultLocale));
    reg(L"ntdll", nullptr, "NtQueryDefaultUILanguage", reinterpret_cast<LPVOID>(&detail_jp::hook_NtQueryDefaultUILanguage), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_NtQueryDefaultUILanguage));

    MH_EnableHook(MH_ALL_HOOKS);
    detail_jp::g_jp_hooks_installed = (ok_count > 0);
    if (summary_out) {
        *summary_out = "JP locale CP932/LCID=0x0411 hooks installed (" + std::to_string(ok_count) + "/28)";
    }
    return detail_jp::g_jp_hooks_installed;
}

inline void set_cjk_font_unify(bool enabled) {
    detail_jp::g_cjk_font_unify.store(enabled, std::memory_order_release);
}

} // namespace okm
