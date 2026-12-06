#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include <string>

namespace okm {

namespace detail_jp {

constexpr UINT kCp932 = 932;
constexpr LCID kLcidJaJp = 0x0411;
constexpr LANGID kLangJaJp = 0x0411;

inline thread_local bool g_in_jp_hook = false;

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
using CreateFontIndirectA_t = HFONT(WINAPI*)(const LOGFONTA*);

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
inline CreateFontIndirectA_t g_orig_CreateFontIndirectA = nullptr;

inline bool g_jp_hooks_installed = false;

inline UINT remap_cp(UINT cp) {
    if (cp == CP_ACP || cp == CP_OEMCP || cp == CP_THREAD_ACP) {
        return kCp932;
    }
    return cp;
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
    if (g_in_jp_hook) return g_orig_MultiByteToWideChar(cp, flags, mb, cbMb, wc, cchWc);
    g_in_jp_hook = true;
    int rc = g_orig_MultiByteToWideChar(remap_cp(cp), flags, mb, cbMb, wc, cchWc);
    g_in_jp_hook = false;
    return rc;
}

inline int WINAPI hook_WideCharToMultiByte(
    UINT cp, DWORD flags, LPCWCH wc, int cchWc, LPSTR mb, int cbMb, LPCCH defChar, LPBOOL usedDef) {
    if (!g_orig_WideCharToMultiByte) return 0;
    if (g_in_jp_hook) {
        return g_orig_WideCharToMultiByte(cp, flags, wc, cchWc, mb, cbMb, defChar, usedDef);
    }
    g_in_jp_hook = true;
    int rc = g_orig_WideCharToMultiByte(remap_cp(cp), flags, wc, cchWc, mb, cbMb, defChar, usedDef);
    g_in_jp_hook = false;
    return rc;
}

    inline HFONT WINAPI hook_CreateFontIndirectA(const LOGFONTA* lplf) {
    if (!g_orig_CreateFontIndirectA) return nullptr;
    if (!lplf) return g_orig_CreateFontIndirectA(lplf);
    if (lplf->lfCharSet == DEFAULT_CHARSET || lplf->lfCharSet == GB2312_CHARSET ||
        lplf->lfCharSet == ANSI_CHARSET) {
        LOGFONTA copy = *lplf;
        copy.lfCharSet = SHIFTJIS_CHARSET;
        return g_orig_CreateFontIndirectA(&copy);
    }
    return g_orig_CreateFontIndirectA(lplf);
}

using CreateWindowExA_t = HWND(WINAPI*)(DWORD, LPCSTR, LPCSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, LPVOID);
using SetWindowTextA_t = BOOL(WINAPI*)(HWND, LPCSTR);
inline CreateWindowExA_t g_orig_CreateWindowExA = nullptr;
inline SetWindowTextA_t g_orig_SetWindowTextA = nullptr;

inline std::wstring cp932_to_wide_jp(const char* s) {
    if (!s || !*s) return {};
    auto mb_fn = g_orig_MultiByteToWideChar ? g_orig_MultiByteToWideChar : MultiByteToWideChar;
    int len = mb_fn(kCp932, 0, s, -1, nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    mb_fn(kCp932, 0, s, -1, out.data(), len);
    return out;
}

inline HWND WINAPI hook_CreateWindowExA(
    DWORD dwExStyle, LPCSTR lpClassName, LPCSTR lpWindowName, DWORD dwStyle,
    int X, int Y, int nWidth, int nHeight, HWND hWndParent, HMENU hMenu, HINSTANCE hInstance, LPVOID lpParam) {
    if (lpClassName && lpWindowName && reinterpret_cast<uintptr_t>(lpClassName) > 0xFFFF) {
        std::wstring cls_w = cp932_to_wide_jp(lpClassName);
        std::wstring wnd_w = cp932_to_wide_jp(lpWindowName);
        if (!cls_w.empty() && !wnd_w.empty()) {
            return CreateWindowExW(dwExStyle, cls_w.c_str(), wnd_w.c_str(), dwStyle,
                                   X, Y, nWidth, nHeight, hWndParent, hMenu, hInstance, lpParam);
        }
    }
    return g_orig_CreateWindowExA
        ? g_orig_CreateWindowExA(dwExStyle, lpClassName, lpWindowName, dwStyle, X, Y, nWidth, nHeight, hWndParent, hMenu, hInstance, lpParam)
        : nullptr;
}

inline BOOL WINAPI hook_SetWindowTextA(HWND hWnd, LPCSTR lpString) {
    if (lpString) {
        std::wstring w = cp932_to_wide_jp(lpString);
        if (!w.empty()) return SetWindowTextW(hWnd, w.c_str());
    }
    return g_orig_SetWindowTextA ? g_orig_SetWindowTextA(hWnd, lpString) : FALSE;
}

inline bool hook_mod_api(const wchar_t* mod_primary, const wchar_t* mod_fallback, const char* name, LPVOID detour, LPVOID* orig) {
    MH_STATUS st = MH_CreateHookApi(mod_primary, name, detour, orig);
    if (st != MH_OK && mod_fallback != nullptr) {
        st = MH_CreateHookApi(mod_fallback, name, detour, orig);
    }
    return st == MH_OK || st == MH_ERROR_ALREADY_CREATED;
}

} // namespace detail_jp

inline bool install_jp_locale_hooks(std::string* summary_out = nullptr) {
    if (detail_jp::g_jp_hooks_installed) {
        if (summary_out) *summary_out = "JP locale hooks already active";
        return true;
    }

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
    reg(L"gdi32", nullptr, "CreateFontIndirectA", reinterpret_cast<LPVOID>(&detail_jp::hook_CreateFontIndirectA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_CreateFontIndirectA));
    if (!GetModuleHandleW(L"user32.dll")) {
        LoadLibraryW(L"user32.dll");
    }
    reg(L"user32", nullptr, "CreateWindowExA", reinterpret_cast<LPVOID>(&detail_jp::hook_CreateWindowExA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_CreateWindowExA));
    reg(L"user32", nullptr, "SetWindowTextA", reinterpret_cast<LPVOID>(&detail_jp::hook_SetWindowTextA), reinterpret_cast<LPVOID*>(&detail_jp::g_orig_SetWindowTextA));

    MH_EnableHook(MH_ALL_HOOKS);
    detail_jp::g_jp_hooks_installed = (ok_count > 0);
    if (summary_out) {
        *summary_out = "JP locale CP932/LCID=0x0411 hooks installed (" + std::to_string(ok_count) + "/13)";
    }
    return detail_jp::g_jp_hooks_installed;
}

} // namespace okm
