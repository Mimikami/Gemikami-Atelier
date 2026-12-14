#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include "okm_common.hpp"
#include "okm_early_log.hpp"
#include "okm_jp_locale.hpp"

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <unordered_map>
#include <vector>

namespace {

// KiriKiri iTVPFunctionExporter minimal COM-like ABI
struct iTVPFunctionExporter {
    virtual bool __stdcall QueryFunctions(const wchar_t** name, void** function, uint32_t count) = 0;
    virtual bool __stdcall QueryFunctionsByNarrowString(const char** name, void** function, uint32_t count) = 0;
};

using TVPGetFunctionExporter_t = iTVPFunctionExporter*(__stdcall*)();
using V2Link_t = HRESULT(__stdcall*)(iTVPFunctionExporter*);

struct tTJSVariantString_Raw {
    const wchar_t* LongString;
    wchar_t ShortString[22];
    int32_t Length;
    int32_t HeapFlag;
    int32_t RefCount;
};

struct ttstr_Raw {
    tTJSVariantString_Raw* VariantString;
};

struct alignas(8) tTJSVariant_Raw {
    uint8_t bytes[32];
};

using TJSAllocVariantString_t = tTJSVariantString_Raw*(__stdcall*)(const wchar_t*);
using TVPExecuteScript2_t = void(__stdcall*)(const ttstr_Raw*, tTJSVariant_Raw*);
using TVPExecuteScript1_t = void(__stdcall*)(const ttstr_Raw*);
using TVPExecuteExpression2_t = void(__stdcall*)(const ttstr_Raw*, tTJSVariant_Raw*);

OkmRuntime* g_rt = nullptr;
std::mutex g_rt_mu;
std::mutex g_title_mu;
std::wstring g_orig_window_title_w;
std::wstring g_last_applied_title_w;
std::unordered_map<std::string, std::wstring> g_last_menu_map;
std::unordered_map<std::string, std::wstring> g_desired_menu_by_path;
std::atomic<HHOOK> g_menu_hook{nullptr};
std::atomic<HWND> g_main_hwnd{nullptr};
thread_local bool t_in_def_settext = false;
std::atomic<bool> g_running{false};
HANDLE g_worker_thread = nullptr;

std::string g_pipe_name;
std::string g_agent_tjs_path;
std::atomic<iTVPFunctionExporter*> g_exporter{nullptr};
std::atomic<bool> g_tjs_loaded{false};
std::atomic<bool> g_ready_sent{false};
std::atomic<bool> g_has_locks{false};
std::atomic<DWORD> g_main_tid{0};

TJSAllocVariantString_t g_TJSAllocVariantString = nullptr;
TVPExecuteScript2_t g_TVPExecuteScript2 = nullptr;
TVPExecuteScript1_t g_TVPExecuteScript1 = nullptr;
TVPExecuteExpression2_t g_TVPExecuteExpression2 = nullptr;
std::atomic<bool> g_tjs_api_bound{false};
std::atomic<bool> g_tjs_abi_calibrated{false};
int g_vs_long_off = -1;
int g_vs_short_off = -1;
int g_var_str_off = -1;
int g_var_vt_off = -1;

using PeekMessageW_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT, UINT);
using PeekMessageA_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT, UINT);
using GetMessageW_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT);
using GetMessageA_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT);
PeekMessageW_t g_orig_PeekMessageW = nullptr;
PeekMessageA_t g_orig_PeekMessageA = nullptr;
GetMessageW_t g_orig_GetMessageW = nullptr;
GetMessageA_t g_orig_GetMessageA = nullptr;

enum class TaskState { Pending, Running, Done, Cancelled };

struct MainTask {
    std::function<void()> fn;
    std::mutex mu;
    std::condition_variable cv;
    TaskState state = TaskState::Pending;
};
std::mutex g_queue_mu;
std::deque<std::shared_ptr<MainTask>> g_tasks;

void notify_log(const std::string& level, const std::string& msg) {
    std::lock_guard<std::mutex> lock(g_rt_mu);
    if (!g_rt) return;
    std::string params = "{\"level\":\"" + okm::json_escape(level) +
                         "\",\"message\":\"" + okm::json_escape(msg) + "\"}";
    okm_rt_notify(g_rt, "log", params.c_str());
}

std::wstring utf8_to_wide(const std::string& s) {
    if (s.empty()) return {};
    int len = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), len);
    return out;
}

std::string read_text_file(const std::string& path) {
    std::wstring wp = utf8_to_wide(path);
    HANDLE h = CreateFileW(wp.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                           nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return {};
    LARGE_INTEGER sz{};
    if (!GetFileSizeEx(h, &sz) || sz.QuadPart <= 0 || sz.QuadPart > 8 * 1024 * 1024) {
        CloseHandle(h);
        return {};
    }
    std::string out(static_cast<size_t>(sz.QuadPart), '\0');
    DWORD total = 0;
    while (total < out.size()) {
        DWORD rd = 0;
        if (!ReadFile(h, out.data() + total, static_cast<DWORD>(out.size() - total), &rd, nullptr) || rd == 0) {
            break;
        }
        total += rd;
    }
    CloseHandle(h);
    out.resize(total);
    return out;
}

iTVPFunctionExporter* seh_call_exporter(TVPGetFunctionExporter_t fn) {
    __try {
        return fn();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return nullptr;
    }
}

tTJSVariantString_Raw* seh_alloc_vstr(TJSAllocVariantString_t fn, const wchar_t* s) {
    __try {
        return fn ? fn(s) : nullptr;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return nullptr;
    }
}

bool seh_exec_script2(TVPExecuteScript2_t fn, const ttstr_Raw* s, tTJSVariant_Raw* res) {
    __try {
        if (!fn || !s) return false;
        fn(s, res);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool seh_exec_script1(TVPExecuteScript1_t fn, const ttstr_Raw* s) {
    __try {
        if (!fn || !s) return false;
        fn(s);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool seh_wcs_starts_with(const wchar_t* ptr, const wchar_t* prefix, size_t count) {
    __try {
        if (!ptr || reinterpret_cast<uintptr_t>(ptr) <= 0x10000) return false;
        for (size_t i = 0; i < count; ++i) {
            if (ptr[i] != prefix[i]) return false;
        }
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

const wchar_t* seh_vstr_c_str(const void* vs, int long_off, int short_off) {
    __try {
        if (!vs || reinterpret_cast<uintptr_t>(vs) <= 0x10000) return nullptr;
        const uint8_t* bytes = reinterpret_cast<const uint8_t*>(vs);
        if (long_off >= 0) {
            const wchar_t* long_ptr = nullptr;
            std::memcpy(&long_ptr, bytes + long_off, sizeof(long_ptr));
            if (long_ptr && reinterpret_cast<uintptr_t>(long_ptr) > 0x10000) {
                return long_ptr;
            }
        }
        if (short_off >= 0) {
            return reinterpret_cast<const wchar_t*>(bytes + short_off);
        }
        return nullptr;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return nullptr;
    }
}

size_t seh_wcslen_bounded(const wchar_t* ws, size_t max_chars) {
    __try {
        if (!ws || reinterpret_cast<uintptr_t>(ws) <= 0x10000) return 0;
        size_t n = 0;
        while (n < max_chars && ws[n] != L'\0') {
            ++n;
        }
        return n;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

bool seh_exec_expr2(TVPExecuteExpression2_t fn, const ttstr_Raw* s, tTJSVariant_Raw* res) {
    __try {
        if (!fn || !s) return false;
        fn(s, res);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool bind_tjs_api(iTVPFunctionExporter* exp) {
    if (g_tjs_api_bound.load()) return true;
    if (!exp) return false;

    const char* alloc_names[] = {
        "tTJSVariantString * ::TJSAllocVariantString(const tjs_char *)"
    };
    void* alloc_fn = nullptr;
    if (exp->QueryFunctionsByNarrowString(alloc_names, &alloc_fn, 1) && alloc_fn) {
        g_TJSAllocVariantString = reinterpret_cast<TJSAllocVariantString_t>(alloc_fn);
    }

    const char* exec2_names[] = {
        "void ::TVPExecuteScript(const ttstr &,tTJSVariant *)",
        "void ::TVPExecuteScript(const ttstr &, tTJSVariant *)"
    };
    for (const char* nm : exec2_names) {
        void* fn = nullptr;
        if (exp->QueryFunctionsByNarrowString(&nm, &fn, 1) && fn) {
            g_TVPExecuteScript2 = reinterpret_cast<TVPExecuteScript2_t>(fn);
            break;
        }
    }

    const char* exec1_names[] = {
        "void ::TVPExecuteScript(const ttstr &)"
    };
    void* exec1_fn = nullptr;
    if (exp->QueryFunctionsByNarrowString(exec1_names, &exec1_fn, 1) && exec1_fn) {
        g_TVPExecuteScript1 = reinterpret_cast<TVPExecuteScript1_t>(exec1_fn);
    }

    const char* expr2_names[] = {
        "void ::TVPExecuteExpression(const ttstr &,tTJSVariant *)",
        "void ::TVPExecuteExpression(const ttstr &, tTJSVariant *)"
    };
    for (const char* nm : expr2_names) {
        void* fn = nullptr;
        if (exp->QueryFunctionsByNarrowString(&nm, &fn, 1) && fn) {
            g_TVPExecuteExpression2 = reinterpret_cast<TVPExecuteExpression2_t>(fn);
            break;
        }
    }

    bool ok = (g_TJSAllocVariantString != nullptr) &&
              (g_TVPExecuteScript2 != nullptr || g_TVPExecuteScript1 != nullptr) &&
              (g_TVPExecuteExpression2 != nullptr);
    g_tjs_api_bound.store(ok);
    okm::write_early_hook_log(
        "krkr",
        std::string("bind_tjs_api ok=") + (ok ? "1" : "0") +
            " alloc=" + (g_TJSAllocVariantString ? "1" : "0") +
            " exec2=" + (g_TVPExecuteScript2 ? "1" : "0") +
            " exec1=" + (g_TVPExecuteScript1 ? "1" : "0") +
            " expr2=" + (g_TVPExecuteExpression2 ? "1" : "0"));
    return ok;
}

bool calibrate_tjs_abi_on_main() {
    if (g_tjs_abi_calibrated.load()) return true;
    if (!g_TJSAllocVariantString || !g_TVPExecuteExpression2) return false;

    tTJSVariantString_Raw* vs_short = seh_alloc_vstr(g_TJSAllocVariantString, L"OKM_SHORT");
    tTJSVariantString_Raw* vs_long = seh_alloc_vstr(g_TJSAllocVariantString, L"OKM_LONG_STRING_0123456789_ABCDEF");
    if (!vs_short || !vs_long) return false;

    int short_off = -1;
    const uint8_t* short_bytes = reinterpret_cast<const uint8_t*>(vs_short);
    for (int off = 0; off <= 64; off += 2) {
        if (seh_wcs_starts_with(reinterpret_cast<const wchar_t*>(short_bytes + off), L"OKM_SHORT", 9)) {
            short_off = off;
            break;
        }
    }

    int long_off = -1;
    const uint8_t* long_bytes = reinterpret_cast<const uint8_t*>(vs_long);
    for (int off = 0; off <= 64; off += static_cast<int>(sizeof(void*))) {
        const wchar_t* p = nullptr;
        std::memcpy(&p, long_bytes + off, sizeof(p));
        if (seh_wcs_starts_with(p, L"OKM_LONG_STRING_", 16)) {
            long_off = off;
            break;
        }
    }

    tTJSVariantString_Raw* vs_expr = seh_alloc_vstr(g_TJSAllocVariantString, L"'OKM_SHORT'");
    if (!vs_expr) return false;
    ttstr_Raw s_expr{vs_expr};
    tTJSVariant_Raw res{};
    if (!seh_exec_expr2(g_TVPExecuteExpression2, &s_expr, &res)) {
        okm::write_early_hook_log("krkr", "calibrate_tjs_abi_on_main: TVPExecuteExpression failed");
        return false;
    }

    int var_str_off = -1;
    for (int off = 0; off <= 24; off += static_cast<int>(sizeof(void*))) {
        void* p = nullptr;
        std::memcpy(&p, res.bytes + off, sizeof(p));
        const wchar_t* ws = seh_vstr_c_str(p, long_off, short_off);
        if (seh_wcs_starts_with(ws, L"OKM_SHORT", 9)) {
            var_str_off = off;
            break;
        }
    }

    int var_vt_off = -1;
    for (int off = 0; off <= 24; off += 4) {
        if (var_str_off >= 0 && off >= var_str_off && off < var_str_off + static_cast<int>(sizeof(void*))) {
            continue;
        }
        int32_t v32 = 0;
        std::memcpy(&v32, res.bytes + off, sizeof(v32));
        if (v32 == 2) {
            var_vt_off = off;
            break;
        }
    }

    if (short_off >= 0 && long_off >= 0 && var_str_off >= 0) {
        g_vs_short_off = short_off;
        g_vs_long_off = long_off;
        g_var_str_off = var_str_off;
        g_var_vt_off = var_vt_off;
        g_tjs_abi_calibrated.store(true);
        okm::write_early_hook_log(
            "krkr",
            "calibrated TJS2 ABI: vs_long=" + std::to_string(g_vs_long_off) +
                " vs_short=" + std::to_string(g_vs_short_off) +
                " var_str=" + std::to_string(g_var_str_off) +
                " var_vt=" + std::to_string(g_var_vt_off));
        return true;
    }

    static const char kHex[] = "0123456789abcdef";
    std::string hex;
    for (int i = 0; i < 24; ++i) {
        uint8_t b = res.bytes[i];
        hex.push_back(kHex[b >> 4]);
        hex.push_back(kHex[b & 0xF]);
    }
    okm::write_early_hook_log(
        "krkr",
        "TJS2 ABI calibration failed: vs_long=" + std::to_string(long_off) +
            " vs_short=" + std::to_string(short_off) +
            " var_str=" + std::to_string(var_str_off) +
            " var_vt=" + std::to_string(var_vt_off) +
            " res=" + hex);
    return false;
}

std::string variant_to_utf8(const tTJSVariant_Raw& v) {
    if (!g_tjs_abi_calibrated.load() || g_var_str_off < 0) return {};
    if (g_var_vt_off >= 0) {
        int32_t vt = 0;
        std::memcpy(&vt, v.bytes + g_var_vt_off, sizeof(vt));
        if (vt != 2) return {}; // tvtString == 2
    }

    void* vs = nullptr;
    std::memcpy(&vs, v.bytes + g_var_str_off, sizeof(vs));
    const wchar_t* ws = seh_vstr_c_str(vs, g_vs_long_off, g_vs_short_off);
    size_t wlen = seh_wcslen_bounded(ws, 1024 * 1024);
    if (!ws || wlen == 0) return {};
    int len = WideCharToMultiByte(CP_UTF8, 0, ws, static_cast<int>(wlen), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(CP_UTF8, 0, ws, static_cast<int>(wlen), out.data(), len, nullptr, nullptr);
    return out;
}

bool tjs_exec_script(const std::string& utf8_code) {
    if (!g_tjs_api_bound.load() || !g_TJSAllocVariantString) return false;
    std::wstring wcode = utf8_to_wide(utf8_code);
    if (wcode.empty() && !utf8_code.empty()) return false;
    tTJSVariantString_Raw* vs = seh_alloc_vstr(g_TJSAllocVariantString, wcode.c_str());
    if (!vs) return false;
    ttstr_Raw s{vs};
    if (g_TVPExecuteScript2) {
        tTJSVariant_Raw dummy{};
        return seh_exec_script2(g_TVPExecuteScript2, &s, &dummy);
    }
    if (g_TVPExecuteScript1) {
        return seh_exec_script1(g_TVPExecuteScript1, &s);
    }
    return false;
}

bool tjs_eval_string(const std::string& utf8_expr, std::string* out_utf8) {
    if (!g_tjs_api_bound.load() || !g_TJSAllocVariantString || !g_TVPExecuteExpression2) return false;
    std::wstring wexpr = utf8_to_wide(utf8_expr);
    if (wexpr.empty() && !utf8_expr.empty()) return false;
    tTJSVariantString_Raw* vs = seh_alloc_vstr(g_TJSAllocVariantString, wexpr.c_str());
    if (!vs) return false;
    ttstr_Raw s{vs};
    tTJSVariant_Raw res{};
    if (!seh_exec_expr2(g_TVPExecuteExpression2, &s, &res)) return false;
    if (out_utf8) *out_utf8 = variant_to_utf8(res);
    return true;
}

std::string tjs_quote_literal(const std::string& s) {
    std::string out = "\"";
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        switch (c) {
            case '\\': out += "\\\\"; break;
            case '"': out += "\\\""; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c >= 0x20) out.push_back(static_cast<char>(c));
                break;
        }
    }
    out.push_back('"');
    return out;
}

void try_discover_exporter() {
    if (g_exporter.load() != nullptr) return;
    HMODULE exe = GetModuleHandleW(nullptr);
    if (!exe) return;
    auto fn = reinterpret_cast<TVPGetFunctionExporter_t>(GetProcAddress(exe, "TVPGetFunctionExporter"));
    if (fn) {
        iTVPFunctionExporter* exp = seh_call_exporter(fn);
        if (exp) {
            g_exporter.store(exp);
            okm::write_early_hook_log("krkr", "discovered TVPGetFunctionExporter");
        } else {
            okm::write_early_hook_log("krkr", "TVPGetFunctionExporter returned null or raised exception");
        }
    }
}

bool run_on_main_thread(std::function<void()> fn) {
    DWORD main_tid = g_main_tid.load();
    if (main_tid == 0) return false;
    if (GetCurrentThreadId() == main_tid) {
        fn();
        return true;
    }
    auto task = std::make_shared<MainTask>();
    task->fn = std::move(fn);
    {
        std::lock_guard<std::mutex> lock(g_queue_mu);
        g_tasks.push_back(task);
    }
    std::unique_lock<std::mutex> lk(task->mu);
    if (!task->cv.wait_for(lk, std::chrono::milliseconds(5000), [&] {
            return task->state == TaskState::Done;
        })) {
        if (task->state == TaskState::Pending) {
            task->state = TaskState::Cancelled;
            return false;
        }
        task->cv.wait(lk, [&] { return task->state == TaskState::Done; });
    }
    return true;
}

LRESULT CALLBACK call_wnd_proc_ret_hook(int nCode, WPARAM wParam, LPARAM lParam);

void drain_main_tasks() {
    DWORD tid = GetCurrentThreadId();
    if (g_main_tid.load() == 0) g_main_tid.store(tid);
    if (tid != g_main_tid.load()) return;

    if (g_menu_hook.load() == nullptr) {
        HHOOK h = SetWindowsHookExW(WH_CALLWNDPROCRET, call_wnd_proc_ret_hook, nullptr, tid);
        if (h) {
            HHOOK expected = nullptr;
            if (!g_menu_hook.compare_exchange_strong(expected, h)) {
                UnhookWindowsHookEx(h);
            }
        }
    }

    static std::atomic<bool> g_in_main_drain{false};
    if (g_in_main_drain.exchange(true)) return;
    for (;;) {
        std::shared_ptr<MainTask> t;
        {
            std::lock_guard<std::mutex> lock(g_queue_mu);
            if (g_tasks.empty()) break;
            t = std::move(g_tasks.front());
            g_tasks.pop_front();
        }
        if (t) {
            {
                std::lock_guard<std::mutex> lk(t->mu);
                if (t->state == TaskState::Cancelled) continue;
                t->state = TaskState::Running;
            }
            t->fn();
            {
                std::lock_guard<std::mutex> lk(t->mu);
                t->state = TaskState::Done;
            }
            t->cv.notify_one();
        }
    }
    g_in_main_drain.store(false);
}

BOOL WINAPI hook_PeekMessageW(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax, UINT wRemoveMsg) {
    drain_main_tasks();
    return g_orig_PeekMessageW ? g_orig_PeekMessageW(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg) : FALSE;
}

BOOL WINAPI hook_PeekMessageA(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax, UINT wRemoveMsg) {
    drain_main_tasks();
    return g_orig_PeekMessageA ? g_orig_PeekMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg) : FALSE;
}

BOOL WINAPI hook_GetMessageW(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax) {
    drain_main_tasks();
    return g_orig_GetMessageW ? g_orig_GetMessageW(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax) : FALSE;
}

BOOL WINAPI hook_GetMessageA(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax) {
    drain_main_tasks();
    return g_orig_GetMessageA ? g_orig_GetMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax) : FALSE;
}

std::atomic<bool> g_trans_font_unify{false};

bool find_menu_prefix(HMENU cur, HMENU target, const std::string& prefix, std::string* out) {
    if (!cur || !target || !out) return false;
    int cnt = GetMenuItemCount(cur);
    for (int i = 0; i < cnt; ++i) {
        HMENU sub = GetSubMenu(cur, i);
        if (!sub) continue;
        std::string next_prefix = prefix.empty() ? std::to_string(i) : (prefix + "." + std::to_string(i));
        if (sub == target) {
            *out = next_prefix;
            return true;
        }
        if (find_menu_prefix(sub, target, next_prefix, out)) {
            return true;
        }
    }
    return false;
}

void apply_cached_popup_menu(HWND hwnd, HMENU hPopup) {
    if (!hwnd || !hPopup) return;
    HMENU hRoot = GetMenu(hwnd);
    if (!hRoot) return;
    std::string prefix;
    if (!find_menu_prefix(hRoot, hPopup, "", &prefix)) return;
    std::lock_guard<std::mutex> tlk(g_title_mu);
    int cnt = GetMenuItemCount(hPopup);
    for (int i = 0; i < cnt; ++i) {
        std::string path = prefix + "." + std::to_string(i);
        auto it = g_desired_menu_by_path.find(path);
        if (it == g_desired_menu_by_path.end() || it->second.empty()) continue;
        std::wstring txt = it->second;
        MENUITEMINFOW mii{};
        mii.cbSize = sizeof(mii);
        mii.fMask = MIIM_STRING;
        mii.dwTypeData = txt.data();
        SetMenuItemInfoW(hPopup, static_cast<UINT>(i), TRUE, &mii);
    }
}

LRESULT CALLBACK call_wnd_proc_ret_hook(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode >= 0 && lParam != 0) {
        const auto* cwp = reinterpret_cast<const CWPRETSTRUCT*>(lParam);
        if (cwp->message == WM_INITMENUPOPUP && HIWORD(cwp->lParam) == 0 && cwp->wParam != 0) {
            apply_cached_popup_menu(cwp->hwnd, reinterpret_cast<HMENU>(cwp->wParam));
        } else if (cwp->message == WM_SETTEXT && !t_in_def_settext && cwp->hwnd != nullptr && cwp->hwnd == g_main_hwnd.load()) {
            std::wstring desired;
            {
                std::lock_guard<std::mutex> tlk(g_title_mu);
                desired = g_last_applied_title_w;
            }
            if (!desired.empty()) {
                t_in_def_settext = true;
                DefWindowProcW(cwp->hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(desired.c_str()));
                t_in_def_settext = false;
            }
        }
    }
    return CallNextHookEx(nullptr, nCode, wParam, lParam);
}

using CreateFontIndirectW_t = HFONT(WINAPI*)(const LOGFONTW*);
using CreateFontW_t = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCWSTR);
using CreateFontA_t = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCSTR);
using CreateFontIndirectA_t = HFONT(WINAPI*)(const LOGFONTA*);

CreateFontIndirectW_t g_orig_CreateFontIndirectW = nullptr;
CreateFontW_t g_orig_CreateFontW = nullptr;
CreateFontA_t g_orig_CreateFontA = nullptr;
CreateFontIndirectA_t g_orig_CreateFontIndirectA_fb = nullptr;

bool is_symbol_or_icon_font_w(const wchar_t* face) {
    if (!face || !*face) return false;
    std::wstring lower;
    for (const wchar_t* p = face; *p; ++p) {
        wchar_t ch = *p;
        lower.push_back((ch >= L'A' && ch <= L'Z') ? static_cast<wchar_t>(ch + (L'a' - L'A')) : ch);
    }
    static constexpr const wchar_t* kSkip[] = {
        L"symbol", L"wingding", L"webding", L"marlett",
        L"fontawesome", L"segoe mdl2", L"segoe fluent",
    };
    for (const wchar_t* pat : kSkip) {
        if (lower.find(pat) != std::wstring::npos) return true;
    }
    return false;
}

bool is_symbol_or_icon_font_a_kr(const char* face) {
    if (!face || !*face) return false;
    std::string lower;
    for (const char* p = face; *p; ++p) {
        char ch = *p;
        lower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + ('a' - 'A')) : ch);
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

HFONT WINAPI hook_CreateFontIndirectW(const LOGFONTW* lplf) {
    if (!g_orig_CreateFontIndirectW) return nullptr;
    if (g_trans_font_unify.load() && lplf && lplf->lfCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_w(lplf->lfFaceName)) {
        LOGFONTW copy = *lplf;
        wcsncpy_s(copy.lfFaceName, LF_FACESIZE, L"Microsoft YaHei", _TRUNCATE);
        copy.lfCharSet = GB2312_CHARSET;
        return g_orig_CreateFontIndirectW(&copy);
    }
    return g_orig_CreateFontIndirectW(lplf);
}

HFONT WINAPI hook_CreateFontW(
    int cHeight, int cWidth, int cEscapement, int cOrientation, int cWeight,
    DWORD bItalic, DWORD bUnderline, DWORD bStrikeOut, DWORD iCharSet,
    DWORD iOutPrecision, DWORD iClipPrecision, DWORD iQuality,
    DWORD iPitchAndFamily, LPCWSTR pszFaceName) {
    if (!g_orig_CreateFontW) return nullptr;
    if (g_trans_font_unify.load() && iCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_w(pszFaceName)) {
        return g_orig_CreateFontW(
            cHeight, cWidth, cEscapement, cOrientation, cWeight,
            bItalic, bUnderline, bStrikeOut, GB2312_CHARSET,
            iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily,
            L"Microsoft YaHei");
    }
    return g_orig_CreateFontW(
        cHeight, cWidth, cEscapement, cOrientation, cWeight,
        bItalic, bUnderline, bStrikeOut, iCharSet,
        iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily, pszFaceName);
}

HFONT WINAPI hook_CreateFontA(
    int cHeight, int cWidth, int cEscapement, int cOrientation, int cWeight,
    DWORD bItalic, DWORD bUnderline, DWORD bStrikeOut, DWORD iCharSet,
    DWORD iOutPrecision, DWORD iClipPrecision, DWORD iQuality,
    DWORD iPitchAndFamily, LPCSTR pszFaceName) {
    if (!g_orig_CreateFontA) return nullptr;
    if (g_trans_font_unify.load() && iCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_a_kr(pszFaceName)) {
        return g_orig_CreateFontA(
            cHeight, cWidth, cEscapement, cOrientation, cWeight,
            bItalic, bUnderline, bStrikeOut, GB2312_CHARSET,
            iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily,
            "Microsoft YaHei");
    }
    return g_orig_CreateFontA(
        cHeight, cWidth, cEscapement, cOrientation, cWeight,
        bItalic, bUnderline, bStrikeOut, iCharSet,
        iOutPrecision, iClipPrecision, iQuality, iPitchAndFamily, pszFaceName);
}

HFONT WINAPI hook_CreateFontIndirectA_fb(const LOGFONTA* lplf) {
    if (!g_orig_CreateFontIndirectA_fb) return nullptr;
    if (g_trans_font_unify.load() && lplf && lplf->lfCharSet != SYMBOL_CHARSET && !is_symbol_or_icon_font_a_kr(lplf->lfFaceName)) {
        LOGFONTA copy = *lplf;
        strncpy_s(copy.lfFaceName, LF_FACESIZE, "Microsoft YaHei", _TRUNCATE);
        copy.lfCharSet = GB2312_CHARSET;
        return g_orig_CreateFontIndirectA_fb(&copy);
    }
    return g_orig_CreateFontIndirectA_fb(lplf);
}

void install_msg_hooks() {
    MH_STATUS init = MH_Initialize();
    if (init != MH_OK && init != MH_ERROR_ALREADY_INITIALIZED) return;
    if (!GetModuleHandleW(L"user32.dll")) LoadLibraryW(L"user32.dll");
    if (!GetModuleHandleW(L"gdi32.dll")) LoadLibraryW(L"gdi32.dll");
    MH_CreateHookApi(L"user32", "PeekMessageW", reinterpret_cast<LPVOID>(&hook_PeekMessageW), reinterpret_cast<LPVOID*>(&g_orig_PeekMessageW));
    MH_CreateHookApi(L"user32", "PeekMessageA", reinterpret_cast<LPVOID>(&hook_PeekMessageA), reinterpret_cast<LPVOID*>(&g_orig_PeekMessageA));
    MH_CreateHookApi(L"user32", "GetMessageW", reinterpret_cast<LPVOID>(&hook_GetMessageW), reinterpret_cast<LPVOID*>(&g_orig_GetMessageW));
    MH_CreateHookApi(L"user32", "GetMessageA", reinterpret_cast<LPVOID>(&hook_GetMessageA), reinterpret_cast<LPVOID*>(&g_orig_GetMessageA));
    MH_CreateHookApi(L"gdi32", "CreateFontIndirectW", reinterpret_cast<LPVOID>(&hook_CreateFontIndirectW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontIndirectW));
    MH_CreateHookApi(L"gdi32", "CreateFontW", reinterpret_cast<LPVOID>(&hook_CreateFontW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontW));
    MH_CreateHookApi(L"gdi32", "CreateFontA", reinterpret_cast<LPVOID>(&hook_CreateFontA), reinterpret_cast<LPVOID*>(&g_orig_CreateFontA));
    MH_CreateHookApi(L"gdi32", "CreateFontIndirectA", reinterpret_cast<LPVOID>(&hook_CreateFontIndirectA_fb), reinterpret_cast<LPVOID*>(&g_orig_CreateFontIndirectA_fb));
    MH_EnableHook(MH_ALL_HOOKS);
}

void on_rpc_request(int64_t req_id, const char* method, const char* params_json, void* /*user_data*/) {
    std::string m = method ? method : "";
    std::string p = (params_json && *params_json) ? params_json : "{}";

    if (!g_tjs_loaded.load()) {
        if (m == "session.ping") {
            okm_rt_reply_ok(g_rt, req_id, "{\"uptimeMs\":0,\"inBattle\":false}");
            return;
        }
        if (m == "krkr.status") {
            bool exp_ready = (g_exporter.load() != nullptr);
            std::string res = std::string("{\"exporterReady\":") + (exp_ready ? "true" : "false") +
                              ",\"version\":\"KiriKiri 2 / Z\",\"title\":\"KiriKiri Game\","
                              "\"currentStorage\":\"\",\"currentLabel\":\"\",\"skipMode\":0,\"autoMode\":0,"
                              "\"activeLockCount\":0,\"uptimeMs\":0}";
            okm_rt_reply_ok(g_rt, req_id, res.c_str());
            return;
        }
        okm_rt_reply_err(
            g_rt,
            req_id,
            -32001,
            "KiriKiri TJS2 agent not loaded yet (waiting for TVPGetFunctionExporter).",
            nullptr);
        return;
    }

    if (m == "locks.sync") {
        g_has_locks.store(p.find("\"locks\":[]") == std::string::npos);
    } else if (m == "lock.set") {
        g_has_locks.store(true);
    } else if (m == "translation.configure") {
        bool en = okm::extract_json_bool(p, "enabled", g_trans_font_unify.load());
        g_trans_font_unify.store(en);
        okm::set_cjk_font_unify(en);
    }

    std::string expr = "global.__okmKrkrDispatch(" + tjs_quote_literal(m) + ", " + tjs_quote_literal(p) + ")";
    std::string raw_resp;
    bool eval_ok = false;
    const bool is_trans_title_sync = (m == "translation.configure" || m == "translation.setEntries");
    auto find_main_process_hwnd = []() -> HWND {
        struct Ctx { DWORD pid; HWND hwnd; } ctx{ GetCurrentProcessId(), nullptr };
        EnumWindows([](HWND hwnd, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<Ctx*>(lp);
            DWORD pid = 0;
            GetWindowThreadProcessId(hwnd, &pid);
            if (pid == c->pid && IsWindowVisible(hwnd) && GetWindowTextLengthW(hwnd) > 0) {
                c->hwnd = hwnd;
                return FALSE;
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&ctx));
        return ctx.hwnd;
    };
    auto wide_to_utf8_local = [](const std::wstring& w) -> std::string {
        if (w.empty()) return {};
        int len = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
        if (len <= 0) return {};
        std::string out(static_cast<size_t>(len), '\0');
        WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
        return out;
    };
    auto out_raw_resp = std::make_shared<std::string>();
    auto out_eval_ok = std::make_shared<bool>(false);
    bool ran = run_on_main_thread([expr, is_trans_title_sync, find_main_process_hwnd, wide_to_utf8_local, out_raw_resp, out_eval_ok] {
        if (is_trans_title_sync) {
            std::lock_guard<std::mutex> tlk(g_title_mu);
            if (g_orig_window_title_w.empty()) {
                HWND hwnd = find_main_process_hwnd();
                if (hwnd) {
                    g_main_hwnd.store(hwnd);
                    int len = GetWindowTextLengthW(hwnd);
                    if (len > 0) {
                        std::wstring buf(static_cast<size_t>(len) + 1, L'\0');
                        int got = GetWindowTextW(hwnd, buf.data(), len + 1);
                        if (got > 0) {
                            buf.resize(static_cast<size_t>(got));
                            g_orig_window_title_w = buf;
                            tjs_exec_script("global.__okmOrigWindowTitle = " + tjs_quote_literal(wide_to_utf8_local(buf)) + ";");
                        }
                    }
                }
            }
        }
        *out_eval_ok = tjs_eval_string(expr, out_raw_resp.get());
        if (is_trans_title_sync && *out_eval_ok) {
            HWND hwnd = find_main_process_hwnd();
            if (hwnd) g_main_hwnd.store(hwnd);
            std::string desired;
            if (hwnd && tjs_eval_string("global.__okmKrkrDesiredTitle()", &desired) && !desired.empty()) {
                std::wstring desired_w = utf8_to_wide(desired);
                std::lock_guard<std::mutex> tlk(g_title_mu);
                if (!desired_w.empty() && desired_w != g_last_applied_title_w) {
                    t_in_def_settext = true;
                    DefWindowProcW(hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(desired_w.c_str()));
                    t_in_def_settext = false;
                    SetWindowPos(hwnd, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
                    g_last_applied_title_w = desired_w;
                }
            }
            std::string menu_dump;
            if (hwnd && tjs_eval_string("global.__okmKrkrMenuDesired()", &menu_dump) && !menu_dump.empty()) {
                HMENU root_menu = GetMenu(hwnd);
                if (root_menu) {
                    std::lock_guard<std::mutex> tlk(g_title_mu);
                    bool any_menu_changed = false;
                    size_t start = 0;
                    while (start < menu_dump.size()) {
                        size_t nl = menu_dump.find('\n', start);
                        if (nl == std::string::npos) nl = menu_dump.size();
                        std::string line = menu_dump.substr(start, nl - start);
                        start = nl + 1;
                        if (!line.empty() && line.back() == '\r') line.pop_back();
                        size_t tab = line.find('\t');
                        if (tab == std::string::npos || tab == 0 || tab + 1 >= line.size()) continue;
                        std::string path = line.substr(0, tab);
                        std::string text = line.substr(tab + 1);
                        std::wstring text_w = utf8_to_wide(text);
                        if (text_w.empty()) continue;
                        g_desired_menu_by_path[path] = text_w;
                        auto it = g_last_menu_map.find(path);
                        if (it != g_last_menu_map.end() && it->second == text_w) continue;
                        std::vector<UINT> idxs;
                        size_t ps = 0;
                        bool valid_path = true;
                        while (ps <= path.size()) {
                            size_t dot = path.find('.', ps);
                            if (dot == std::string::npos) dot = path.size();
                            if (dot == ps) { valid_path = false; break; }
                            try {
                                idxs.push_back(static_cast<UINT>(std::stoul(path.substr(ps, dot - ps))));
                            } catch (...) {
                                valid_path = false;
                                break;
                            }
                            if (dot == path.size()) break;
                            ps = dot + 1;
                        }
                        if (!valid_path || idxs.empty()) continue;
                        HMENU cur_menu = root_menu;
                        for (size_t k = 0; k + 1 < idxs.size() && cur_menu; ++k) {
                            cur_menu = GetSubMenu(cur_menu, static_cast<int>(idxs[k]));
                        }
                        if (!cur_menu) continue;
                        MENUITEMINFOW mii{};
                        mii.cbSize = sizeof(mii);
                        mii.fMask = MIIM_STRING;
                        mii.dwTypeData = text_w.data();
                        if (SetMenuItemInfoW(cur_menu, idxs.back(), TRUE, &mii)) {
                            g_last_menu_map[path] = text_w;
                            any_menu_changed = true;
                        }
                    }
                    if (any_menu_changed) {
                        DrawMenuBar(hwnd);
                    }
                }
            }
        }
    });

    if (ran) {
        raw_resp = std::move(*out_raw_resp);
        eval_ok = *out_eval_ok;
    }

    if (!ran) {
        okm_rt_reply_err(g_rt, req_id, -32002, "Main UI thread timed out executing TJS2 RPC", nullptr);
        return;
    }
    if (!eval_ok || raw_resp.empty()) {
        okm_rt_reply_err(g_rt, req_id, -32003, "TJS2 __okmKrkrDispatch returned empty or threw", nullptr);
        return;
    }

    int ok_val = static_cast<int>(okm::extract_json_int(raw_resp, "ok", 0));
    if (ok_val == 1) {
        size_t pos = raw_resp.find("\"result\":");
        size_t end = raw_resp.rfind('}');
        if (pos != std::string::npos && end != std::string::npos && end > pos + 9) {
            std::string result_json = raw_resp.substr(pos + 9, end - (pos + 9));
            okm_rt_reply_ok(g_rt, req_id, result_json.c_str());
            return;
        }
        okm_rt_reply_ok(g_rt, req_id, "null");
        return;
    }

    int err_code = static_cast<int>(okm::extract_json_int(raw_resp, "code", -32000));
    std::string err_msg = okm::extract_json_string(raw_resp, "message");
    if (err_msg.empty()) err_msg = "TJS2 agent error";
    okm_rt_reply_err(g_rt, req_id, err_code, err_msg.c_str(), nullptr);
}

void send_krkr_ready() {
    if (g_ready_sent.load()) return;
    std::string ready_json;
    if (g_tjs_loaded.load()) {
        auto out_ready = std::make_shared<std::string>();
        if (run_on_main_thread([out_ready] {
                tjs_eval_string("global.__okmKrkrReadyInfo()", out_ready.get());
            })) {
            ready_json = std::move(*out_ready);
        }
        okm::write_early_hook_log("krkr", "session.ready payload: " + ready_json);
    }
    if (ready_json.empty() || ready_json[0] != '{') {
        ready_json =
            "{\"engineId\":\"krkr\",\"engineVersion\":\"KiriKiri 2 / Z\",\"gameTitle\":\"KiriKiri Game\","
            "\"capabilities\":[\"krkr.panel\",\"store.kv\",\"adv.control\",\"scripts.custom\",\"locks\"]}";
    }
    std::lock_guard<std::mutex> lock(g_rt_mu);
    if (!g_rt) return;
    int32_t rc = okm_rt_notify(g_rt, "session.ready", ready_json.c_str());
    okm::write_early_hook_log("krkr", "sent session.ready rc=" + std::to_string(rc));
    g_ready_sent.store(true);
}

void worker_thread() {
    okm::write_early_hook_log("krkr", "worker_thread started");
    std::vector<char> buf(4096, '\0');
    int32_t rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    if (rc < 0) {
        buf.resize(static_cast<size_t>(-rc) + 1, '\0');
        rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    }
    if (rc != 0) {
        okm::write_early_hook_log("krkr", "boot config read failed rc=" + std::to_string(rc));
        return;
    }

    std::string boot_json(buf.data());
    g_pipe_name = okm::extract_json_string(boot_json, "pipeName");
    g_agent_tjs_path = okm::extract_json_string(boot_json, "runtimeDir");
    bool jp_locale = okm::extract_json_bool(boot_json, "jpLocale", false);

    std::string jp_summary;
    if (jp_locale) {
        okm::install_jp_locale_hooks(&jp_summary);
        okm::write_early_hook_log("krkr", jp_summary);
    }

    install_msg_hooks();

    if (!g_pipe_name.empty()) {
        OkmRuntime* rt = okm_rt_connect(g_pipe_name.c_str(), on_rpc_request, nullptr);
        {
            std::lock_guard<std::mutex> lock(g_rt_mu);
            g_rt = rt;
        }
        if (rt) {
            std::string hello = "{\"engine\":\"krkr\",\"pid\":" + std::to_string(GetCurrentProcessId()) + "}";
            okm_rt_notify(rt, "hook.ready", hello.c_str());
            if (!jp_summary.empty()) notify_log("info", jp_summary);
        }
    }

    int ticks = 0;
    while (g_running.load()) {
        try_discover_exporter();
        iTVPFunctionExporter* exp = g_exporter.load();
        if (exp && !g_tjs_loaded.load() && !g_agent_tjs_path.empty() && g_main_tid.load() != 0) {
            if (bind_tjs_api(exp)) {
                bool abi_ok = g_tjs_abi_calibrated.load();
                if (!abi_ok) {
                    auto out_abi = std::make_shared<bool>(false);
                    if (run_on_main_thread([out_abi] {
                            *out_abi = calibrate_tjs_abi_on_main();
                        })) {
                        abi_ok = *out_abi;
                    }
                }
                std::string probe;
                auto out_probe = std::make_shared<std::string>();
                bool probe_ran = abi_ok && run_on_main_thread([out_probe] {
                    tjs_eval_string("typeof global == 'Object' ? '1' : '0'", out_probe.get());
                });
                if (probe_ran) {
                    probe = std::move(*out_probe);
                }
                if (!probe_ran || probe != "1") {
                    if (ticks % 10 == 0) {
                        okm::write_early_hook_log(
                            "krkr",
                            "deferring krkr-agent.tjs until TJS2 global ready (ran=" +
                                std::to_string(probe_ran ? 1 : 0) + ", probe=" + probe + ")");
                    }
                } else {
                    std::string tjs_src = read_text_file(g_agent_tjs_path);
                    if (!tjs_src.empty()) {
                        auto out_exec = std::make_shared<bool>(false);
                        bool ran = run_on_main_thread([tjs_src, out_exec] {
                            *out_exec = tjs_exec_script(tjs_src);
                        });
                        bool exec_ok = ran && *out_exec;
                        if (ran && exec_ok) {
                            g_tjs_loaded.store(true);
                            okm::write_early_hook_log("krkr", "executed krkr-agent.tjs (" + std::to_string(tjs_src.size()) + " bytes)");
                            notify_log("info", "KiriKiri TJS2 agent loaded");
                        } else {
                            okm::write_early_hook_log(
                                "krkr",
                                "failed to execute krkr-agent.tjs ran=" + std::to_string(ran ? 1 : 0) +
                                    " exec_ok=" + std::to_string(exec_ok ? 1 : 0));
                        }
                    }
                }
            }
        }
        if (!g_ready_sent.load() && (g_tjs_loaded.load() || ticks >= 25)) {
            send_krkr_ready();
        }
        if (g_tjs_loaded.load() && g_has_locks.load()) {
            run_on_main_thread([] {
                std::string dummy;
                tjs_eval_string("global.__okmKrkrTickLocks()", &dummy);
            });
        }
        ++ticks;
        Sleep(150);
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

BOOL APIENTRY DllMain(HMODULE hModule, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hModule);
        char boot_buf[4096] = {};
        if (okm_rt_read_boot_config(GetCurrentProcessId(), boot_buf, sizeof(boot_buf)) == 0) {
            std::string boot_json(boot_buf);
            if (okm::extract_json_bool(boot_json, "jpLocale", false)) {
                int iat_patched = okm::install_early_exe_jp_iat_hooks();
                okm::write_early_hook_log("krkr", "DllMain early EXE JP IAT hooks patched=" + std::to_string(iat_patched));
            }
        }
        g_running.store(true);
        g_worker_thread = CreateThread(nullptr, 0, worker_thread_proc, nullptr, 0, nullptr);
    } else if (reason == DLL_PROCESS_DETACH) {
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
