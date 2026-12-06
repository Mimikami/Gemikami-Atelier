#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include "okm_common.hpp"
#include "okm_early_log.hpp"
#include "okm_jp_locale.hpp"

#include <atomic>
#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cwchar>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {

OkmRuntime* g_rt = nullptr;
std::mutex g_rt_mu;
std::atomic<bool> g_running{false};
HANDLE g_worker_thread = nullptr;

std::string g_pipe_name;
std::string g_game_dir;
std::string g_agent_js_path;
std::string g_engine_id = "rm-mvmz";
int g_cdp_port = 0;

using CreateFileW_t = HANDLE(WINAPI*)(
    LPCWSTR lpFileName,
    DWORD dwDesiredAccess,
    DWORD dwShareMode,
    LPSECURITY_ATTRIBUTES lpSecurityAttributes,
    DWORD dwCreationDisposition,
    DWORD dwFlagsAndAttributes,
    HANDLE hTemplateFile);

using GetFileAttributesExW_t = BOOL(WINAPI*)(
    LPCWSTR lpFileName,
    GET_FILEEX_INFO_LEVELS fInfoLevelId,
    LPVOID lpFileInformation);

using FindFirstFileExW_t = HANDLE(WINAPI*)(
    LPCWSTR lpFileName,
    FINDEX_INFO_LEVELS fInfoLevelId,
    LPVOID lpFindFileData,
    FINDEX_SEARCH_OPS fSearchOp,
    LPVOID lpSearchFilter,
    DWORD dwAdditionalFlags);

CreateFileW_t g_orig_CreateFileW = nullptr;
GetFileAttributesExW_t g_orig_GetFileAttributesExW = nullptr;
FindFirstFileExW_t g_orig_FindFirstFileExW = nullptr;
thread_local bool g_in_fs_hook = false;
std::mutex g_splice_mu;
std::wstring g_cached_main_path;

std::string json_escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default: out.push_back(c); break;
        }
    }
    return out;
}

void notify_log(const std::string& level, const std::string& msg) {
    std::lock_guard<std::mutex> lock(g_rt_mu);
    if (!g_rt) return;
    std::string params = "{\"level\":\"" + json_escape(level) +
                         "\",\"message\":\"" + json_escape(msg) + "\"}";
    okm_rt_notify(g_rt, "log", params.c_str());
}

std::string wide_to_utf8(const std::wstring& w) {
    if (w.empty()) return {};
    int len = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
    return out;
}

std::wstring utf8_to_wide(const std::string& s) {
    if (s.empty()) return {};
    int len = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), len);
    return out;
}

std::wstring normalize_lower_path(const wchar_t* path) {
    if (!path) return {};
    std::wstring out(path);
    for (auto& ch : out) {
        if (ch == L'/') ch = L'\\';
        else ch = static_cast<wchar_t>(towlower(ch));
    }
    return out;
}

bool ends_with(const std::wstring& s, const std::wstring& suffix) {
    return s.size() >= suffix.size() &&
           s.compare(s.size() - suffix.size(), suffix.size(), suffix) == 0;
}

std::string read_file_bytes_raw(const std::wstring& path) {
    HANDLE h = g_orig_CreateFileW
        ? g_orig_CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                             nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr)
        : CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                      nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return {};
    LARGE_INTEGER size{};
    if (!GetFileSizeEx(h, &size) || size.QuadPart <= 0 || size.QuadPart > 32 * 1024 * 1024) {
        CloseHandle(h);
        return {};
    }
    std::string buf(static_cast<size_t>(size.QuadPart), '\0');
    DWORD total = 0;
    while (total < buf.size()) {
        DWORD read_now = 0;
        if (!ReadFile(h, buf.data() + total, static_cast<DWORD>(buf.size() - total), &read_now, nullptr) || read_now == 0) {
            break;
        }
        total += read_now;
    }
    CloseHandle(h);
    buf.resize(total);
    return buf;
}

bool write_file_bytes_raw(const std::wstring& path, const std::string& data) {
    HANDLE h = g_orig_CreateFileW
        ? g_orig_CreateFileW(path.c_str(), GENERIC_WRITE, FILE_SHARE_READ,
                             nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr)
        : CreateFileW(path.c_str(), GENERIC_WRITE, FILE_SHARE_READ,
                      nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return false;
    DWORD total = 0;
    while (total < data.size()) {
        DWORD written = 0;
        if (!WriteFile(h, data.data() + total, static_cast<DWORD>(data.size() - total), &written, nullptr) || written == 0) {
            CloseHandle(h);
            return false;
        }
        total += written;
    }
    CloseHandle(h);
    return true;
}

std::wstring temp_file_path(const wchar_t* prefix, const wchar_t* ext) {
    wchar_t tmp_dir[MAX_PATH] = {};
    DWORD len = GetTempPathW(MAX_PATH, tmp_dir);
    if (len == 0 || len >= MAX_PATH) return {};
    std::wstringstream ss;
    ss << tmp_dir << prefix << GetCurrentProcessId() << ext;
    return ss.str();
}

std::wstring build_spliced_main_js(const std::wstring& orig_path) {
    std::lock_guard<std::mutex> lock(g_splice_mu);
    if (!g_cached_main_path.empty()) return g_cached_main_path;

    std::wstring agent_w = utf8_to_wide(g_agent_js_path);
    std::string agent_js = read_file_bytes_raw(agent_w);
    if (agent_js.empty()) return {};

    std::string orig_js = read_file_bytes_raw(orig_path);
    if (orig_js.empty()) return {};

    std::string combined;
    combined.reserve(orig_js.size() + agent_js.size() + 32);
    combined += orig_js;
    combined += "\n;\n";
    combined += agent_js;
    combined += "\n";

    std::wstring out_path = temp_file_path(L"okm_mvmz_main_", L".js");
    if (out_path.empty() || !write_file_bytes_raw(out_path, combined)) return {};
    g_cached_main_path = out_path;
    return g_cached_main_path;
}

bool is_target_main_js(const wchar_t* path) {
    if (!path || wcschr(path, L'*') != nullptr || wcschr(path, L'?') != nullptr) {
        return false;
    }
    std::wstring norm = normalize_lower_path(path);
    if (g_engine_id == "tyrano-webshell") {
        return ends_with(norm, L"\\tyrano\\tyrano.js") || ends_with(norm, L"\\tyrano\\libs.js");
    }
    return ends_with(norm, L"\\www\\js\\main.js") || ends_with(norm, L"\\js\\main.js");
}

HANDLE WINAPI hook_CreateFileW(
    LPCWSTR lpFileName,
    DWORD dwDesiredAccess,
    DWORD dwShareMode,
    LPSECURITY_ATTRIBUTES lpSecurityAttributes,
    DWORD dwCreationDisposition,
    DWORD dwFlagsAndAttributes,
    HANDLE hTemplateFile) {
    if (!g_in_fs_hook && lpFileName && !g_agent_js_path.empty() &&
        (dwDesiredAccess & (GENERIC_WRITE | FILE_WRITE_DATA | FILE_APPEND_DATA)) == 0 &&
        (dwCreationDisposition == OPEN_EXISTING || dwCreationDisposition == OPEN_ALWAYS) &&
        is_target_main_js(lpFileName)) {
        g_in_fs_hook = true;
        std::wstring redirected = build_spliced_main_js(lpFileName);
        if (!redirected.empty()) {
            notify_log("info", "Redirected main.js to " + wide_to_utf8(redirected));
            HANDLE h = g_orig_CreateFileW(
                redirected.c_str(),
                dwDesiredAccess,
                dwShareMode | FILE_SHARE_READ,
                lpSecurityAttributes,
                dwCreationDisposition,
                dwFlagsAndAttributes,
                hTemplateFile);
            g_in_fs_hook = false;
            return h;
        }
        g_in_fs_hook = false;
    }
    return g_orig_CreateFileW(
        lpFileName,
        dwDesiredAccess,
        dwShareMode,
        lpSecurityAttributes,
        dwCreationDisposition,
        dwFlagsAndAttributes,
        hTemplateFile);
}

BOOL WINAPI hook_GetFileAttributesExW(
    LPCWSTR lpFileName,
    GET_FILEEX_INFO_LEVELS fInfoLevelId,
    LPVOID lpFileInformation) {
    if (!g_in_fs_hook && !g_agent_js_path.empty() && is_target_main_js(lpFileName)) {
        g_in_fs_hook = true;
        std::wstring redirected = build_spliced_main_js(lpFileName);
        if (!redirected.empty()) {
            BOOL ok = g_orig_GetFileAttributesExW(redirected.c_str(), fInfoLevelId, lpFileInformation);
            if (ok && fInfoLevelId == GetFileExInfoStandard && lpFileInformation) {
                auto* data = reinterpret_cast<WIN32_FILE_ATTRIBUTE_DATA*>(lpFileInformation);
                notify_log("info", "Redirected GetFileAttributesExW(main.js) size=" + std::to_string(data->nFileSizeLow));
            }
            g_in_fs_hook = false;
            return ok;
        }
        g_in_fs_hook = false;
    }
    return g_orig_GetFileAttributesExW(lpFileName, fInfoLevelId, lpFileInformation);
}

HANDLE WINAPI hook_FindFirstFileExW(
    LPCWSTR lpFileName,
    FINDEX_INFO_LEVELS fInfoLevelId,
    LPVOID lpFindFileData,
    FINDEX_SEARCH_OPS fSearchOp,
    LPVOID lpSearchFilter,
    DWORD dwAdditionalFlags) {
    if (!g_in_fs_hook && !g_agent_js_path.empty() && is_target_main_js(lpFileName)) {
        g_in_fs_hook = true;
        std::wstring redirected = build_spliced_main_js(lpFileName);
        if (!redirected.empty()) {
            HANDLE h = g_orig_FindFirstFileExW(
                redirected.c_str(),
                fInfoLevelId,
                lpFindFileData,
                fSearchOp,
                lpSearchFilter,
                dwAdditionalFlags);
            if (h != INVALID_HANDLE_VALUE && lpFindFileData &&
                (fInfoLevelId == FindExInfoStandard || fInfoLevelId == FindExInfoBasic)) {
                auto* fd = reinterpret_cast<WIN32_FIND_DATAW*>(lpFindFileData);
                wcsncpy_s(fd->cFileName, MAX_PATH, L"main.js", _TRUNCATE);
                fd->cAlternateFileName[0] = L'\0';
                notify_log("info", "Redirected FindFirstFileExW(main.js) size=" + std::to_string(fd->nFileSizeLow));
            }
            g_in_fs_hook = false;
            return h;
        }
        g_in_fs_hook = false;
    }
    return g_orig_FindFirstFileExW(
        lpFileName,
        fInfoLevelId,
        lpFindFileData,
        fSearchOp,
        lpSearchFilter,
        dwAdditionalFlags);
}

bool hook_kernel_api(const char* name, LPVOID detour, LPVOID* orig) {
    MH_STATUS st = MH_CreateHookApi(L"kernelbase", name, detour, orig);
    if (st != MH_OK) {
        st = MH_CreateHookApi(L"kernel32", name, detour, orig);
    }
    return st == MH_OK;
}

std::string install_fs_hooks() {
    MH_STATUS init_st = MH_Initialize();
    if (init_st != MH_OK && init_st != MH_ERROR_ALREADY_INITIALIZED) {
        return "MH_Initialize failed";
    }
    bool cf = hook_kernel_api("CreateFileW", reinterpret_cast<LPVOID>(&hook_CreateFileW), reinterpret_cast<LPVOID*>(&g_orig_CreateFileW));
    bool ga = hook_kernel_api("GetFileAttributesExW", reinterpret_cast<LPVOID>(&hook_GetFileAttributesExW), reinterpret_cast<LPVOID*>(&g_orig_GetFileAttributesExW));
    bool ff = hook_kernel_api("FindFirstFileExW", reinterpret_cast<LPVOID>(&hook_FindFirstFileExW), reinterpret_cast<LPVOID*>(&g_orig_FindFirstFileExW));
    MH_STATUS en = MH_EnableHook(MH_ALL_HOOKS);
    return std::string("FS hooks (enable=") + std::to_string(static_cast<int>(en)) +
           "): CreateFileW=" + (cf ? "ok" : "fail") +
           ", GetFileAttributesExW=" + (ga ? "ok" : "fail") +
           ", FindFirstFileExW=" + (ff ? "ok" : "fail");
}

void on_rpc_request(int64_t req_id, const char* method, const char* /*params_json*/, void* /*user_data*/) {
    std::string m = method ? method : "";
    if (m == "session.ping") {
        std::string res = "{\"engine\":\"" + json_escape(g_engine_id) +
                          "\",\"hook\":\"native-mvmz\",\"cdpPort\":" +
                          std::to_string(g_cdp_port) + "}";
        okm_rt_reply_ok(g_rt, req_id, res.c_str());
        return;
    }
    okm_rt_reply_err(g_rt, req_id, -32601, "Method not handled by native stub; awaiting JS agent", nullptr);
}

void worker_thread() {
    okm::write_early_hook_log("mvmz", "worker_thread started");
    std::vector<char> buf(4096, '\0');
    int32_t rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    if (rc < 0) {
        buf.resize(static_cast<size_t>(-rc) + 1, '\0');
        rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    }
    if (rc != 0) {
        okm::write_early_hook_log("mvmz", "okm_rt_read_boot_config failed rc=" + std::to_string(rc));
        return;
    }
    std::string boot_json(buf.data());
    g_pipe_name = okm::extract_json_string(boot_json, "pipeName");
    g_game_dir = okm::extract_json_string(boot_json, "gameDir");
    g_agent_js_path = okm::extract_json_string(boot_json, "runtimeDir");
    std::string parsed_engine = okm::extract_json_string(boot_json, "engineId");
    if (!parsed_engine.empty()) g_engine_id = parsed_engine;
    g_cdp_port = okm::extract_json_int(boot_json, "cdpPort", 0);
    bool jp_locale = boot_json.find("\"jpLocale\":true") != std::string::npos;
    okm::write_early_hook_log("mvmz", "boot config loaded pipe=" + g_pipe_name + " agent=" + g_agent_js_path);

    std::string jp_summary;
    if (jp_locale) {
        okm::install_jp_locale_hooks(&jp_summary);
        okm::write_early_hook_log("mvmz", jp_summary);
    }

    std::string fs_summary;
    if (!g_agent_js_path.empty()) {
        fs_summary = install_fs_hooks();
        okm::write_early_hook_log("mvmz", fs_summary);
    }

    if (!g_pipe_name.empty()) {
        OkmRuntime* rt = okm_rt_connect(g_pipe_name.c_str(), on_rpc_request, nullptr);
        {
            std::lock_guard<std::mutex> lock(g_rt_mu);
            g_rt = rt;
        }
        okm::write_early_hook_log("mvmz", std::string("okm_rt_connect ") + (rt ? "ok" : "failed"));
        if (rt) {
            std::string hello = "{\"engine\":\"" + json_escape(g_engine_id) + "\",\"pid\":" +
                                std::to_string(GetCurrentProcessId()) + "}";
            okm_rt_notify(rt, "hook.ready", hello.c_str());
            if (!jp_summary.empty()) {
                notify_log("info", jp_summary);
            }
            if (!fs_summary.empty()) {
                notify_log("info", fs_summary + " (agent=" + g_agent_js_path + ")");
            }
        }
    }

    while (g_running.load()) {
        Sleep(100);
    }

    std::lock_guard<std::mutex> lock(g_rt_mu);
    if (g_rt) {
        okm_rt_destroy(g_rt);
        g_rt = nullptr;
    }
}

} // namespace

DWORD WINAPI worker_thread_proc(LPVOID) {
    worker_thread();
    return 0;
}

BOOL APIENTRY DllMain(HMODULE hModule, DWORD ul_reason_for_call, LPVOID /*lpReserved*/) {
    if (ul_reason_for_call == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hModule);
        g_running.store(true);
        g_worker_thread = CreateThread(nullptr, 0, worker_thread_proc, nullptr, 0, nullptr);
    } else if (ul_reason_for_call == DLL_PROCESS_DETACH) {
        g_running.store(false);
        if (g_worker_thread) {
            WaitForSingleObject(g_worker_thread, 500);
            CloseHandle(g_worker_thread);
            g_worker_thread = nullptr;
        }
        MH_DisableHook(MH_ALL_HOOKS);
        MH_Uninitialize();
    }
    return TRUE;
}
