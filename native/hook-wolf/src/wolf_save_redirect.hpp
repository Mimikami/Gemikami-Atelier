#pragma once

// ============================================================================
// Smart Save Redirection Hooks (MinHook)
// ============================================================================

using CreateFileW_t = HANDLE(WINAPI*)(LPCWSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE);
using CreateFileA_t = HANDLE(WINAPI*)(LPCSTR, DWORD, DWORD, LPSECURITY_ATTRIBUTES, DWORD, DWORD, HANDLE);
using CreateDirectoryW_t = BOOL(WINAPI*)(LPCWSTR, LPSECURITY_ATTRIBUTES);
using CreateDirectoryA_t = BOOL(WINAPI*)(LPCSTR, LPSECURITY_ATTRIBUTES);
using FindFirstFileW_t = HANDLE(WINAPI*)(LPCWSTR, LPWIN32_FIND_DATAW);
using FindFirstFileA_t = HANDLE(WINAPI*)(LPCSTR, LPWIN32_FIND_DATAA);
using FindFirstFileExW_t = HANDLE(WINAPI*)(LPCWSTR, FINDEX_INFO_LEVELS, LPVOID, FINDEX_SEARCH_OPS, LPVOID, DWORD);
using GetFileAttributesW_t = DWORD(WINAPI*)(LPCWSTR);
using GetFileAttributesA_t = DWORD(WINAPI*)(LPCSTR);
using GetFileAttributesExW_t = BOOL(WINAPI*)(LPCWSTR, GET_FILEEX_INFO_LEVELS, LPVOID);
using GetFileAttributesExA_t = BOOL(WINAPI*)(LPCSTR, GET_FILEEX_INFO_LEVELS, LPVOID);
using DeleteFileW_t = BOOL(WINAPI*)(LPCWSTR);
using DeleteFileA_t = BOOL(WINAPI*)(LPCSTR);
using MoveFileW_t = BOOL(WINAPI*)(LPCWSTR, LPCWSTR);
using MoveFileA_t = BOOL(WINAPI*)(LPCSTR, LPCSTR);
using MoveFileExW_t = BOOL(WINAPI*)(LPCWSTR, LPCWSTR, DWORD);
using MoveFileExA_t = BOOL(WINAPI*)(LPCSTR, LPCSTR, DWORD);
using CopyFileW_t = BOOL(WINAPI*)(LPCWSTR, LPCWSTR, BOOL);
using CopyFileA_t = BOOL(WINAPI*)(LPCSTR, LPCSTR, BOOL);
using GetFinalPathNameByHandleW_t = DWORD(WINAPI*)(HANDLE, LPWSTR, DWORD, DWORD);
using GetFinalPathNameByHandleA_t = DWORD(WINAPI*)(HANDLE, LPSTR, DWORD, DWORD);
using GetFileInformationByHandleEx_t = BOOL(WINAPI*)(HANDLE, FILE_INFO_BY_HANDLE_CLASS, LPVOID, DWORD);

CreateFileW_t g_orig_CreateFileW = nullptr;
CreateFileA_t g_orig_CreateFileA = nullptr;
CreateDirectoryW_t g_orig_CreateDirectoryW = nullptr;
CreateDirectoryA_t g_orig_CreateDirectoryA = nullptr;
FindFirstFileW_t g_orig_FindFirstFileW = nullptr;
FindFirstFileA_t g_orig_FindFirstFileA = nullptr;
FindFirstFileExW_t g_orig_FindFirstFileExW = nullptr;
GetFileAttributesW_t g_orig_GetFileAttributesW = nullptr;
GetFileAttributesA_t g_orig_GetFileAttributesA = nullptr;
GetFileAttributesExW_t g_orig_GetFileAttributesExW = nullptr;
GetFileAttributesExA_t g_orig_GetFileAttributesExA = nullptr;
DeleteFileW_t g_orig_DeleteFileW = nullptr;
DeleteFileA_t g_orig_DeleteFileA = nullptr;
MoveFileW_t g_orig_MoveFileW = nullptr;
MoveFileA_t g_orig_MoveFileA = nullptr;
MoveFileExW_t g_orig_MoveFileExW = nullptr;
MoveFileExA_t g_orig_MoveFileExA = nullptr;
CopyFileW_t g_orig_CopyFileW = nullptr;
CopyFileA_t g_orig_CopyFileA = nullptr;
GetFinalPathNameByHandleW_t g_orig_GetFinalPathNameByHandleW = nullptr;
GetFinalPathNameByHandleA_t g_orig_GetFinalPathNameByHandleA = nullptr;
GetFileInformationByHandleEx_t g_orig_GetFileInformationByHandleEx = nullptr;

inline bool rewrite_save_path_w(LPCWSTR input, std::wstring& out, bool* matched_save_dir_root = nullptr) {
    return okm::wolf_path::rewrite_save_path_w(g_save_cfg, input, out, matched_save_dir_root);
}

inline bool unrewrite_save_path_w(const std::wstring& input, std::wstring& out) {
    return okm::wolf_path::unrewrite_save_path_w(g_save_cfg, input, out);
}

HANDLE WINAPI hook_CreateFileW(LPCWSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
                               LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
                               DWORD dwFlagsAndAttributes, HANDLE hTemplateFile) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CreateFileW(redir.c_str(), dwDesiredAccess, dwShareMode,
                                      lpSecurityAttributes, dwCreationDisposition,
                                      dwFlagsAndAttributes, hTemplateFile);
        }
    }
    return g_orig_CreateFileW(lpFileName, dwDesiredAccess, dwShareMode,
                              lpSecurityAttributes, dwCreationDisposition,
                              dwFlagsAndAttributes, hTemplateFile);
}

HANDLE WINAPI hook_CreateFileA(LPCSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
                               LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
                               DWORD dwFlagsAndAttributes, HANDLE hTemplateFile) {
    if (!tls_flag_is_set(g_tls_in_save) && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CreateFileW(redir.c_str(), dwDesiredAccess, dwShareMode,
                                      lpSecurityAttributes, dwCreationDisposition,
                                      dwFlagsAndAttributes, hTemplateFile);
        }
    }
    return g_orig_CreateFileA(lpFileName, dwDesiredAccess, dwShareMode,
                              lpSecurityAttributes, dwCreationDisposition,
                              dwFlagsAndAttributes, hTemplateFile);
}

BOOL WINAPI hook_CreateDirectoryW(LPCWSTR lpPathName, LPSECURITY_ATTRIBUTES lpSecurityAttributes) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        if (rewrite_save_path_w(lpPathName, redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CreateDirectoryW(redir.c_str(), lpSecurityAttributes);
        }
    }
    return g_orig_CreateDirectoryW(lpPathName, lpSecurityAttributes);
}

BOOL WINAPI hook_CreateDirectoryA(LPCSTR lpPathName, LPSECURITY_ATTRIBUTES lpSecurityAttributes) {
    if (!tls_flag_is_set(g_tls_in_save) && lpPathName) {
        std::wstring w = acp_to_wide(lpPathName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CreateDirectoryW(redir.c_str(), lpSecurityAttributes);
        }
    }
    return g_orig_CreateDirectoryA(lpPathName, lpSecurityAttributes);
}

HANDLE WINAPI hook_FindFirstFileW(LPCWSTR lpFileName, LPWIN32_FIND_DATAW lpFindFileData) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        bool is_dir_root = false;
        if (rewrite_save_path_w(lpFileName, redir, &is_dir_root)) {
            TlsGuard guard(g_tls_in_save);
            HANDLE h = g_orig_FindFirstFileW(redir.c_str(), lpFindFileData);
            if (is_dir_root && h != INVALID_HANDLE_VALUE && lpFindFileData) {
                std::wcscpy(lpFindFileData->cFileName, L"Save");
                lpFindFileData->cAlternateFileName[0] = L'\0';
            }
            return h;
        }
    }
    return g_orig_FindFirstFileW(lpFileName, lpFindFileData);
}

HANDLE WINAPI hook_FindFirstFileA(LPCSTR lpFileName, LPWIN32_FIND_DATAA lpFindFileData) {
    if (!tls_flag_is_set(g_tls_in_save) && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        bool is_dir_root = false;
        if (rewrite_save_path_w(w.c_str(), redir, &is_dir_root)) {
            std::string redir_a = wide_to_acp(redir);
            TlsGuard guard(g_tls_in_save);
            HANDLE h = g_orig_FindFirstFileA(redir_a.c_str(), lpFindFileData);
            if (is_dir_root && h != INVALID_HANDLE_VALUE && lpFindFileData) {
                std::strcpy(lpFindFileData->cFileName, "Save");
                lpFindFileData->cAlternateFileName[0] = '\0';
            }
            return h;
        }
    }
    return g_orig_FindFirstFileA(lpFileName, lpFindFileData);
}

DWORD WINAPI hook_GetFileAttributesW(LPCWSTR lpFileName) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_GetFileAttributesW(redir.c_str());
        }
    }
    return g_orig_GetFileAttributesW(lpFileName);
}

DWORD WINAPI hook_GetFileAttributesA(LPCSTR lpFileName) {
    if (!tls_flag_is_set(g_tls_in_save) && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_GetFileAttributesW(redir.c_str());
        }
    }
    return g_orig_GetFileAttributesA(lpFileName);
}

HANDLE WINAPI hook_FindFirstFileExW(LPCWSTR lpFileName, FINDEX_INFO_LEVELS fInfoLevelId, LPVOID lpFindFileData,
                                    FINDEX_SEARCH_OPS fSearchOp, LPVOID lpSearchFilter, DWORD dwAdditionalFlags) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        bool is_dir_root = false;
        if (rewrite_save_path_w(lpFileName, redir, &is_dir_root)) {
            TlsGuard guard(g_tls_in_save);
            HANDLE h = g_orig_FindFirstFileExW(redir.c_str(), fInfoLevelId, lpFindFileData,
                                             fSearchOp, lpSearchFilter, dwAdditionalFlags);
            if (is_dir_root && h != INVALID_HANDLE_VALUE && lpFindFileData &&
                (fInfoLevelId == FindExInfoStandard || fInfoLevelId == FindExInfoBasic)) {
                auto* wfd = reinterpret_cast<LPWIN32_FIND_DATAW>(lpFindFileData);
                std::wcscpy(wfd->cFileName, L"Save");
                wfd->cAlternateFileName[0] = L'\0';
            }
            return h;
        }
    }
    return g_orig_FindFirstFileExW(lpFileName, fInfoLevelId, lpFindFileData,
                                   fSearchOp, lpSearchFilter, dwAdditionalFlags);
}

BOOL WINAPI hook_GetFileAttributesExW(LPCWSTR lpFileName, GET_FILEEX_INFO_LEVELS fInfoLevelId, LPVOID lpFileInformation) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_GetFileAttributesExW(redir.c_str(), fInfoLevelId, lpFileInformation);
        }
    }
    return g_orig_GetFileAttributesExW(lpFileName, fInfoLevelId, lpFileInformation);
}

BOOL WINAPI hook_GetFileAttributesExA(LPCSTR lpFileName, GET_FILEEX_INFO_LEVELS fInfoLevelId, LPVOID lpFileInformation) {
    if (!tls_flag_is_set(g_tls_in_save) && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_GetFileAttributesExW(redir.c_str(), fInfoLevelId, lpFileInformation);
        }
    }
    return g_orig_GetFileAttributesExA(lpFileName, fInfoLevelId, lpFileInformation);
}

BOOL WINAPI hook_DeleteFileW(LPCWSTR lpFileName) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_DeleteFileW(redir.c_str());
        }
    }
    return g_orig_DeleteFileW(lpFileName);
}

BOOL WINAPI hook_DeleteFileA(LPCSTR lpFileName) {
    if (!tls_flag_is_set(g_tls_in_save) && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_DeleteFileW(redir.c_str());
        }
    }
    return g_orig_DeleteFileA(lpFileName);
}

BOOL WINAPI hook_MoveFileW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_MoveFileW(m_src ? r_src.c_str() : lpExistingFileName,
                                    m_dst ? r_dst.c_str() : lpNewFileName);
        }
    }
    return g_orig_MoveFileW(lpExistingFileName, lpNewFileName);
}

BOOL WINAPI hook_MoveFileA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName) {
    if (!tls_flag_is_set(g_tls_in_save) && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_MoveFileW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr));
        }
    }
    return g_orig_MoveFileA(lpExistingFileName, lpNewFileName);
}

BOOL WINAPI hook_MoveFileExW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName, DWORD dwFlags) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_MoveFileExW(m_src ? r_src.c_str() : lpExistingFileName,
                                      m_dst ? r_dst.c_str() : lpNewFileName, dwFlags);
        }
    }
    return g_orig_MoveFileExW(lpExistingFileName, lpNewFileName, dwFlags);
}

BOOL WINAPI hook_MoveFileExA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName, DWORD dwFlags) {
    if (!tls_flag_is_set(g_tls_in_save) && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_MoveFileExW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr),
                dwFlags);
        }
    }
    return g_orig_MoveFileExA(lpExistingFileName, lpNewFileName, dwFlags);
}

BOOL WINAPI hook_CopyFileW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName, BOOL bFailIfExists) {
    if (!tls_flag_is_set(g_tls_in_save)) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CopyFileW(m_src ? r_src.c_str() : lpExistingFileName,
                                    m_dst ? r_dst.c_str() : lpNewFileName, bFailIfExists);
        }
    }
    return g_orig_CopyFileW(lpExistingFileName, lpNewFileName, bFailIfExists);
}

BOOL WINAPI hook_CopyFileA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName, BOOL bFailIfExists) {
    if (!tls_flag_is_set(g_tls_in_save) && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            TlsGuard guard(g_tls_in_save);
            return g_orig_CopyFileW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr),
                bFailIfExists);
        }
    }
    return g_orig_CopyFileA(lpExistingFileName, lpNewFileName, bFailIfExists);
}

DWORD WINAPI hook_GetFinalPathNameByHandleW(HANDLE hFile, LPWSTR lpszFilePath, DWORD cchFilePath, DWORD dwFlags) {
    if (!tls_flag_is_set(g_tls_in_save) && g_orig_GetFinalPathNameByHandleW) {
        TlsGuard guard(g_tls_in_save);
        std::wstring buf(512, L'\0');
        DWORD n = g_orig_GetFinalPathNameByHandleW(hFile, buf.data(), static_cast<DWORD>(buf.size()), dwFlags);
        if (n >= buf.size()) {
            buf.resize(n + 1, L'\0');
            n = g_orig_GetFinalPathNameByHandleW(hFile, buf.data(), static_cast<DWORD>(buf.size()), dwFlags);
        }
        if (n == 0) return 0;
        buf.resize(n);
        std::wstring mapped;
        const std::wstring& result = unrewrite_save_path_w(buf, mapped) ? mapped : buf;
        if (!lpszFilePath || cchFilePath < result.size() + 1) {
            SetLastError(ERROR_NOT_ENOUGH_MEMORY);
            return static_cast<DWORD>(result.size() + 1);
        }
        std::wmemcpy(lpszFilePath, result.data(), result.size());
        lpszFilePath[result.size()] = L'\0';
        return static_cast<DWORD>(result.size());
    }
    return g_orig_GetFinalPathNameByHandleW(hFile, lpszFilePath, cchFilePath, dwFlags);
}

DWORD WINAPI hook_GetFinalPathNameByHandleA(HANDLE hFile, LPSTR lpszFilePath, DWORD cchFilePath, DWORD dwFlags) {
    if (!tls_flag_is_set(g_tls_in_save) && g_orig_GetFinalPathNameByHandleW) {
        TlsGuard guard(g_tls_in_save);
        std::wstring buf(512, L'\0');
        DWORD n = g_orig_GetFinalPathNameByHandleW(hFile, buf.data(), static_cast<DWORD>(buf.size()), dwFlags);
        if (n >= buf.size()) {
            buf.resize(n + 1, L'\0');
            n = g_orig_GetFinalPathNameByHandleW(hFile, buf.data(), static_cast<DWORD>(buf.size()), dwFlags);
        }
        if (n == 0) return 0;
        buf.resize(n);
        std::wstring mapped;
        const std::wstring& wide_res = unrewrite_save_path_w(buf, mapped) ? mapped : buf;
        std::string acp_res = wide_to_acp(wide_res);
        if (!lpszFilePath || cchFilePath < acp_res.size() + 1) {
            SetLastError(ERROR_NOT_ENOUGH_MEMORY);
            return static_cast<DWORD>(acp_res.size() + 1);
        }
        std::memcpy(lpszFilePath, acp_res.data(), acp_res.size());
        lpszFilePath[acp_res.size()] = '\0';
        return static_cast<DWORD>(acp_res.size());
    }
    return g_orig_GetFinalPathNameByHandleA(hFile, lpszFilePath, cchFilePath, dwFlags);
}

BOOL WINAPI hook_GetFileInformationByHandleEx(HANDLE hFile, FILE_INFO_BY_HANDLE_CLASS FileInformationClass,
                                              LPVOID lpFileInformation, DWORD dwBufferSize) {
    BOOL ok = g_orig_GetFileInformationByHandleEx(hFile, FileInformationClass, lpFileInformation, dwBufferSize);
    if (ok && !tls_flag_is_set(g_tls_in_save) && FileInformationClass == FileNameInfo &&
        lpFileInformation && dwBufferSize >= sizeof(FILE_NAME_INFO)) {
        TlsGuard guard(g_tls_in_save);
        auto* info = reinterpret_cast<FILE_NAME_INFO*>(lpFileInformation);
        size_t max_chars = (dwBufferSize - offsetof(FILE_NAME_INFO, FileName)) / sizeof(wchar_t);
        size_t actual_chars = info->FileNameLength / sizeof(wchar_t);
        if (actual_chars > 0 && actual_chars <= max_chars) {
            std::wstring actual(info->FileName, actual_chars);
            std::wstring mapped;
            if (unrewrite_save_path_w(actual, mapped) && mapped.size() <= max_chars) {
                std::wmemcpy(info->FileName, mapped.data(), mapped.size());
                info->FileNameLength = static_cast<DWORD>(mapped.size() * sizeof(wchar_t));
                if (mapped.size() < max_chars) {
                    info->FileName[mapped.size()] = L'\0';
                }
            }
        }
    }
    return ok;
}

bool install_save_redirect_hooks(const std::string& game_dir_utf8, const std::string& redirect_dir_utf8) {
    if (redirect_dir_utf8.empty()) return false;
    g_save_redirect_dir_utf8 = redirect_dir_utf8;
    okm::wolf_path::init_save_redirect_config(
        g_save_cfg,
        utf8_to_wide(game_dir_utf8),
        utf8_to_wide(redirect_dir_utf8)
    );

    std::error_code ec;
    std::filesystem::create_directories(std::filesystem::path(g_save_cfg.redirect_dir_w), ec);

    MH_STATUS mh_st = MH_Initialize();
    if (mh_st != MH_OK && mh_st != MH_ERROR_ALREADY_INITIALIZED) {
        return false;
    }
    HMODULE kbase = GetModuleHandleW(L"KernelBase.dll");
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    if (!kbase && !k32) return false;

    int hook_count = 0;
    auto hook_api = [&](const char* name, LPVOID detour, LPVOID* orig) {
        FARPROC p = kbase ? GetProcAddress(kbase, name) : nullptr;
        if (!p && k32) p = GetProcAddress(k32, name);
        if (!p) return;
        if (MH_CreateHook(reinterpret_cast<LPVOID>(p), detour, orig) == MH_OK &&
            MH_EnableHook(reinterpret_cast<LPVOID>(p)) == MH_OK) {
            ++hook_count;
        }
    };

    hook_api("CreateFileW", reinterpret_cast<LPVOID>(hook_CreateFileW), reinterpret_cast<LPVOID*>(&g_orig_CreateFileW));
    hook_api("CreateFileA", reinterpret_cast<LPVOID>(hook_CreateFileA), reinterpret_cast<LPVOID*>(&g_orig_CreateFileA));
    hook_api("CreateDirectoryW", reinterpret_cast<LPVOID>(hook_CreateDirectoryW), reinterpret_cast<LPVOID*>(&g_orig_CreateDirectoryW));
    hook_api("CreateDirectoryA", reinterpret_cast<LPVOID>(hook_CreateDirectoryA), reinterpret_cast<LPVOID*>(&g_orig_CreateDirectoryA));
    hook_api("FindFirstFileW", reinterpret_cast<LPVOID>(hook_FindFirstFileW), reinterpret_cast<LPVOID*>(&g_orig_FindFirstFileW));
    hook_api("FindFirstFileA", reinterpret_cast<LPVOID>(hook_FindFirstFileA), reinterpret_cast<LPVOID*>(&g_orig_FindFirstFileA));
    hook_api("FindFirstFileExW", reinterpret_cast<LPVOID>(hook_FindFirstFileExW), reinterpret_cast<LPVOID*>(&g_orig_FindFirstFileExW));
    hook_api("GetFileAttributesW", reinterpret_cast<LPVOID>(hook_GetFileAttributesW), reinterpret_cast<LPVOID*>(&g_orig_GetFileAttributesW));
    hook_api("GetFileAttributesA", reinterpret_cast<LPVOID>(hook_GetFileAttributesA), reinterpret_cast<LPVOID*>(&g_orig_GetFileAttributesA));
    hook_api("GetFileAttributesExW", reinterpret_cast<LPVOID>(hook_GetFileAttributesExW), reinterpret_cast<LPVOID*>(&g_orig_GetFileAttributesExW));
    hook_api("GetFileAttributesExA", reinterpret_cast<LPVOID>(hook_GetFileAttributesExA), reinterpret_cast<LPVOID*>(&g_orig_GetFileAttributesExA));
    hook_api("DeleteFileW", reinterpret_cast<LPVOID>(hook_DeleteFileW), reinterpret_cast<LPVOID*>(&g_orig_DeleteFileW));
    hook_api("DeleteFileA", reinterpret_cast<LPVOID>(hook_DeleteFileA), reinterpret_cast<LPVOID*>(&g_orig_DeleteFileA));
    hook_api("MoveFileW", reinterpret_cast<LPVOID>(hook_MoveFileW), reinterpret_cast<LPVOID*>(&g_orig_MoveFileW));
    hook_api("MoveFileA", reinterpret_cast<LPVOID>(hook_MoveFileA), reinterpret_cast<LPVOID*>(&g_orig_MoveFileA));
    hook_api("MoveFileExW", reinterpret_cast<LPVOID>(hook_MoveFileExW), reinterpret_cast<LPVOID*>(&g_orig_MoveFileExW));
    hook_api("MoveFileExA", reinterpret_cast<LPVOID>(hook_MoveFileExA), reinterpret_cast<LPVOID*>(&g_orig_MoveFileExA));
    hook_api("CopyFileW", reinterpret_cast<LPVOID>(hook_CopyFileW), reinterpret_cast<LPVOID*>(&g_orig_CopyFileW));
    hook_api("CopyFileA", reinterpret_cast<LPVOID>(hook_CopyFileA), reinterpret_cast<LPVOID*>(&g_orig_CopyFileA));
    hook_api("GetFinalPathNameByHandleW", reinterpret_cast<LPVOID>(hook_GetFinalPathNameByHandleW), reinterpret_cast<LPVOID*>(&g_orig_GetFinalPathNameByHandleW));
    hook_api("GetFinalPathNameByHandleA", reinterpret_cast<LPVOID>(hook_GetFinalPathNameByHandleA), reinterpret_cast<LPVOID*>(&g_orig_GetFinalPathNameByHandleA));
    hook_api("GetFileInformationByHandleEx", reinterpret_cast<LPVOID>(hook_GetFileInformationByHandleEx), reinterpret_cast<LPVOID*>(&g_orig_GetFileInformationByHandleEx));
    okm::write_early_hook_log("wolf", "save redirect API hooks installed: " + std::to_string(hook_count) + "/22");
    g_save_hooks_installed = (hook_count > 0);
    return g_save_hooks_installed;
}
