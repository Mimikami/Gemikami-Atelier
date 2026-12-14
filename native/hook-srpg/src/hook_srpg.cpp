#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <activscp.h>
#include <oleauto.h>
#include <MinHook.h>
#include "okm_common.hpp"
#include "okm_early_log.hpp"
#include "okm_jp_locale.hpp"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <vector>

namespace {

OkmRuntime* g_rt = nullptr;
std::mutex g_rt_mu;
std::atomic<bool> g_running{false};
HANDLE g_worker_thread = nullptr;

std::string g_pipe_name;
std::string g_agent_js_path;

IActiveScript* g_active_script = nullptr;
IActiveScriptParse* g_script_parse = nullptr;
IDispatch* g_script_disp = nullptr;
std::atomic<DWORD> g_sta_tid{0};
std::atomic<bool> g_agent_loaded{false};
std::atomic<bool> g_ready_sent{false};
std::atomic<bool> g_has_locks{false};
std::atomic<bool> g_trans_font_unify{false};
std::mutex g_title_mu;
std::wstring g_orig_window_title_w;
std::wstring g_last_applied_title_w;

using CoCreateInstance_t = HRESULT(WINAPI*)(REFCLSID, LPUNKNOWN, DWORD, REFIID, LPVOID*);
using PeekMessageW_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT, UINT);
using PeekMessageA_t = BOOL(WINAPI*)(LPMSG, HWND, UINT, UINT, UINT);
using CreateFontIndirectW_t = HFONT(WINAPI*)(const LOGFONTW*);
using CreateFontW_t = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCWSTR);

CoCreateInstance_t g_orig_CoCreateInstance = nullptr;
PeekMessageW_t g_orig_PeekMessageW = nullptr;
PeekMessageA_t g_orig_PeekMessageA = nullptr;
CreateFontIndirectW_t g_orig_CreateFontIndirectW = nullptr;
CreateFontW_t g_orig_CreateFontW = nullptr;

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

enum class TaskState { Pending, Running, Done, Cancelled };

struct StaTask {
    std::function<void()> fn;
    std::mutex mu;
    std::condition_variable cv;
    TaskState state = TaskState::Pending;
};
std::mutex g_queue_mu;
std::deque<std::shared_ptr<StaTask>> g_tasks;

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

std::string wide_to_utf8(const std::wstring& w) {
    if (w.empty()) return {};
    int len = WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(CP_UTF8, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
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

bool run_on_sta_thread(std::function<void()> fn) {
    if (g_sta_tid.load() == 0 || GetCurrentThreadId() == g_sta_tid.load()) {
        fn();
        return true;
    }
    auto task = std::make_shared<StaTask>();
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

bool eval_js_expr(const std::wstring& code, std::string* out_utf8 = nullptr) {
    if (!g_script_parse) return false;
    VARIANT res{};
    VariantInit(&res);
    EXCEPINFO ex{};
    HRESULT hr = g_script_parse->ParseScriptText(
        code.c_str(),
        nullptr,
        nullptr,
        nullptr,
        0,
        0,
        SCRIPTTEXT_ISEXPRESSION,
        &res,
        &ex);
    if (SUCCEEDED(hr)) {
        if (out_utf8) {
            if (res.vt == VT_BSTR && res.bstrVal) {
                *out_utf8 = wide_to_utf8(std::wstring(res.bstrVal, SysStringLen(res.bstrVal)));
            } else if (res.vt == VT_BOOL) {
                *out_utf8 = (res.boolVal == VARIANT_TRUE) ? "true" : "false";
            } else if (res.vt == VT_I4) {
                *out_utf8 = std::to_string(res.lVal);
            }
        }
        VariantClear(&res);
        return true;
    }
    VariantClear(&res);
    return false;
}

bool exec_js_stmt(const std::wstring& code) {
    if (!g_script_parse) return false;
    EXCEPINFO ex{};
    HRESULT hr = g_script_parse->ParseScriptText(
        code.c_str(),
        nullptr,
        nullptr,
        nullptr,
        0,
        0,
        SCRIPTTEXT_ISVISIBLE,
        nullptr,
        &ex);
    if (FAILED(hr)) {
        std::string desc = (ex.bstrDescription)
            ? wide_to_utf8(std::wstring(ex.bstrDescription, SysStringLen(ex.bstrDescription)))
            : "";
        if (ex.bstrSource) SysFreeString(ex.bstrSource);
        if (ex.bstrDescription) SysFreeString(ex.bstrDescription);
        if (ex.bstrHelpFile) SysFreeString(ex.bstrHelpFile);
        char hexbuf[32];
        std::snprintf(hexbuf, sizeof(hexbuf), "0x%08lX", static_cast<unsigned long>(hr));
        std::string msg = std::string("ParseScriptText failed hr=") + hexbuf + " desc=" + desc;
        okm::write_early_hook_log("srpg", msg);
        notify_log("warn", msg);
        return false;
    }
    return true;
}

std::string js_string_literal(const std::string& s) {
    std::string out = "\"";
    for (unsigned char c : s) {
        switch (c) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned>(c));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    out.push_back('"');
    return out;
}

std::string call_global_js_fn(const wchar_t* fn_name, const std::vector<std::string>& args) {
    if (g_active_script) {
        if (!g_script_disp) {
            g_active_script->GetScriptDispatch(nullptr, &g_script_disp);
        }
        if (g_script_disp) {
            DISPID dispid = DISPID_UNKNOWN;
            LPOLESTR names[1] = { const_cast<LPOLESTR>(fn_name) };
            if (SUCCEEDED(g_script_disp->GetIDsOfNames(IID_NULL, names, 1, LOCALE_USER_DEFAULT, &dispid))) {
                std::vector<VARIANT> vargs(args.size());
                for (size_t i = 0; i < args.size(); ++i) {
                    size_t rev = args.size() - 1 - i;
                    VariantInit(&vargs[i]);
                    vargs[i].vt = VT_BSTR;
                    std::wstring w = utf8_to_wide(args[rev]);
                    vargs[i].bstrVal = SysAllocStringLen(w.data(), static_cast<UINT>(w.size()));
                }

                DISPPARAMS dp{};
                dp.cArgs = static_cast<UINT>(vargs.size());
                dp.rgvarg = vargs.empty() ? nullptr : vargs.data();

                VARIANT ret{};
                VariantInit(&ret);
                EXCEPINFO ex{};
                HRESULT hr = g_script_disp->Invoke(dispid, IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_METHOD, &dp, &ret, &ex, nullptr);

                for (auto& v : vargs) VariantClear(&v);
                if (SUCCEEDED(hr) && ret.vt == VT_BSTR && ret.bstrVal) {
                    std::string out = wide_to_utf8(std::wstring(ret.bstrVal, SysStringLen(ret.bstrVal)));
                    VariantClear(&ret);
                    return out;
                }
                VariantClear(&ret);
            }
        }
    }

    // Fallback: evaluate call expression directly via IActiveScriptParse
    std::string expr = wide_to_utf8(fn_name) + "(";
    for (size_t i = 0; i < args.size(); ++i) {
        if (i > 0) expr += ",";
        expr += js_string_literal(args[i]);
    }
    expr += ")";
    std::string eval_out;
    if (eval_js_expr(utf8_to_wide(expr), &eval_out)) {
        return eval_out;
    }
    return {};
}

void maybe_bootstrap_agent_on_sta() {
    if (!g_script_parse || g_ready_sent.load()) return;
    static ULONGLONG s_last_attempt = 0;
    static int s_diag_count = 0;
    ULONGLONG now = GetTickCount64();
    if (now - s_last_attempt < 250) return;
    s_last_attempt = now;

    if (!g_agent_loaded.load()) {
        std::string ready_flag;
        bool has_scripts = eval_js_expr(
            L"typeof root !== 'undefined' && typeof SceneManager !== 'undefined'",
            &ready_flag) && ready_flag == "true";
        if (s_diag_count < 8) {
            std::string root_type;
            eval_js_expr(L"typeof root", &root_type);
            okm::write_early_hook_log("srpg", "bootstrap probe: typeof root=" + root_type + " ready=" + ready_flag);
            ++s_diag_count;
        }
        if (!has_scripts) return;

        std::string src = read_text_file(g_agent_js_path);
        if (src.empty()) {
            okm::write_early_hook_log("srpg", "srpg-agent.js empty or missing: " + g_agent_js_path);
            return;
        }
        if (exec_js_stmt(utf8_to_wide(src))) {
            g_agent_loaded.store(true);
            okm::write_early_hook_log("srpg", "injected srpg-agent.js on STA thread (" + std::to_string(src.size()) + " bytes)");
        }
    }
    if (g_agent_loaded.load() && !g_ready_sent.load()) {
        std::string ready_json = call_global_js_fn(L"__okmSrpgReadyInfo", {});
        if (!ready_json.empty()) {
            std::lock_guard<std::mutex> lock(g_rt_mu);
            if (g_rt) {
                okm_rt_notify(g_rt, "session.ready", ready_json.c_str());
                g_ready_sent.store(true);
                okm::write_early_hook_log("srpg", "sent session.ready");
            }
        } else {
            okm::write_early_hook_log("srpg", "__okmSrpgReadyInfo returned empty");
        }
    }
}

void drain_sta_tasks() {
    DWORD tid = GetCurrentThreadId();
    if (g_sta_tid.load() == 0 && g_script_parse != nullptr) {
        g_sta_tid.store(tid);
    }
    if (g_sta_tid.load() != 0 && tid != g_sta_tid.load()) return;

    static std::atomic<bool> g_in_sta_drain{false};
    if (g_in_sta_drain.exchange(true)) return;
    maybe_bootstrap_agent_on_sta();

    if (g_agent_loaded.load() && g_has_locks.load()) {
        static ULONGLONG s_last_lock_tick = 0;
        ULONGLONG now = GetTickCount64();
        if (now - s_last_lock_tick >= 150) {
            s_last_lock_tick = now;
            call_global_js_fn(L"__okmSrpgTickLocks", {});
        }
    }

    for (;;) {
        std::shared_ptr<StaTask> t;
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
    g_in_sta_drain.store(false);
}

HRESULT WINAPI hook_CoCreateInstance(REFCLSID rclsid, LPUNKNOWN pUnkOuter, DWORD dwClsContext, REFIID riid, LPVOID* ppv) {
    HRESULT hr = g_orig_CoCreateInstance
        ? g_orig_CoCreateInstance(rclsid, pUnkOuter, dwClsContext, riid, ppv)
        : E_FAIL;
    if (SUCCEEDED(hr) && ppv && *ppv && !g_ready_sent.load()) {
        if (IsEqualIID(riid, IID_IActiveScript)) {
            IActiveScript* scr = static_cast<IActiveScript*>(*ppv);
            IActiveScriptParse* parse = nullptr;
            if (SUCCEEDED(scr->QueryInterface(IID_IActiveScriptParse, reinterpret_cast<void**>(&parse)))) {
                if (g_script_disp) { g_script_disp->Release(); g_script_disp = nullptr; }
                if (g_script_parse) { g_script_parse->Release(); g_script_parse = nullptr; }
                if (g_active_script) { g_active_script->Release(); g_active_script = nullptr; }
                scr->AddRef();
                g_active_script = scr;
                g_script_parse = parse;
                g_agent_loaded.store(false);
                g_sta_tid.store(GetCurrentThreadId());
                okm::write_early_hook_log("srpg", "captured IActiveScript / IActiveScriptParse");
            }
        } else if (IsEqualIID(riid, IID_IActiveScriptParse) && !g_script_parse) {
            IActiveScriptParse* parse = static_cast<IActiveScriptParse*>(*ppv);
            IActiveScript* scr = nullptr;
            if (SUCCEEDED(parse->QueryInterface(IID_IActiveScript, reinterpret_cast<void**>(&scr)))) {
                parse->AddRef();
                g_active_script = scr;
                g_script_parse = parse;
                g_sta_tid.store(GetCurrentThreadId());
                okm::write_early_hook_log("srpg", "captured IActiveScriptParse / IActiveScript");
            }
        }
    }
    return hr;
}

BOOL WINAPI hook_PeekMessageW(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax, UINT wRemoveMsg) {
    drain_sta_tasks();
    return g_orig_PeekMessageW ? g_orig_PeekMessageW(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg) : FALSE;
}

BOOL WINAPI hook_PeekMessageA(LPMSG lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax, UINT wRemoveMsg) {
    drain_sta_tasks();
    return g_orig_PeekMessageA ? g_orig_PeekMessageA(lpMsg, hWnd, wMsgFilterMin, wMsgFilterMax, wRemoveMsg) : FALSE;
}

void install_hooks() {
    MH_STATUS init = MH_Initialize();
    if (init != MH_OK && init != MH_ERROR_ALREADY_INITIALIZED) return;
    if (!GetModuleHandleW(L"ole32.dll")) LoadLibraryW(L"ole32.dll");
    if (!GetModuleHandleW(L"user32.dll")) LoadLibraryW(L"user32.dll");
    if (!GetModuleHandleW(L"gdi32.dll")) LoadLibraryW(L"gdi32.dll");
    if (MH_CreateHookApi(L"combase", "CoCreateInstance", reinterpret_cast<LPVOID>(&hook_CoCreateInstance), reinterpret_cast<LPVOID*>(&g_orig_CoCreateInstance)) != MH_OK) {
        MH_CreateHookApi(L"ole32", "CoCreateInstance", reinterpret_cast<LPVOID>(&hook_CoCreateInstance), reinterpret_cast<LPVOID*>(&g_orig_CoCreateInstance));
    }
    MH_CreateHookApi(L"user32", "PeekMessageW", reinterpret_cast<LPVOID>(&hook_PeekMessageW), reinterpret_cast<LPVOID*>(&g_orig_PeekMessageW));
    MH_CreateHookApi(L"user32", "PeekMessageA", reinterpret_cast<LPVOID>(&hook_PeekMessageA), reinterpret_cast<LPVOID*>(&g_orig_PeekMessageA));
    MH_CreateHookApi(L"gdi32", "CreateFontIndirectW", reinterpret_cast<LPVOID>(&hook_CreateFontIndirectW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontIndirectW));
    MH_CreateHookApi(L"gdi32", "CreateFontW", reinterpret_cast<LPVOID>(&hook_CreateFontW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontW));
    MH_EnableHook(MH_ALL_HOOKS);
}

void on_rpc_request(int64_t req_id, const char* method, const char* params_json, void* /*user_data*/) {
    std::string m = method ? method : "";
    std::string p = params_json ? params_json : "{}";

    if (m == "session.ping" && !g_agent_loaded.load()) {
        okm_rt_reply_ok(g_rt, req_id, "{\"uptimeMs\":0,\"inBattle\":false}");
        return;
    }

    if (!g_agent_loaded.load()) {
        okm_rt_reply_err(g_rt, req_id, -32001, "SRPG Studio JScript agent not ready yet", nullptr);
        return;
    }

    if (m == "lock.set") {
        g_has_locks.store(true);
    }
    if (m == "translation.configure") {
        g_trans_font_unify.store(okm::extract_json_bool(p, "enabled", g_trans_font_unify.load()));
    }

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

    const bool is_trans_title_sync = (m == "translation.configure" || m == "translation.setEntries");
    auto out_raw = std::make_shared<std::string>();
    if (!run_on_sta_thread([m, p, is_trans_title_sync, find_main_process_hwnd, out_raw] {
            if (is_trans_title_sync) {
                std::lock_guard<std::mutex> tlk(g_title_mu);
                if (g_orig_window_title_w.empty()) {
                    HWND hwnd = find_main_process_hwnd();
                    if (hwnd) {
                        int len = GetWindowTextLengthW(hwnd);
                        if (len > 0) {
                            std::wstring buf(static_cast<size_t>(len) + 1, L'\0');
                            int got = GetWindowTextW(hwnd, buf.data(), len + 1);
                            if (got > 0) {
                                buf.resize(static_cast<size_t>(got));
                                g_orig_window_title_w = buf;
                                g_last_applied_title_w = buf;
                                std::string lit = js_string_literal(wide_to_utf8(buf));
                                exec_js_stmt(L"__okmOrigWindowTitle = " + utf8_to_wide(lit) + L";");
                            }
                        }
                    }
                }
            }
            *out_raw = call_global_js_fn(L"__okmSrpgDispatch", { m, p });
            if (is_trans_title_sync) {
                std::string desired = call_global_js_fn(L"__okmSrpgDesiredTitle", {});
                if (!desired.empty()) {
                    std::wstring desired_w = utf8_to_wide(desired);
                    std::lock_guard<std::mutex> tlk(g_title_mu);
                    if (!desired_w.empty() && desired_w != g_last_applied_title_w) {
                        HWND hwnd = find_main_process_hwnd();
                        if (hwnd) {
                            SetWindowTextW(hwnd, desired_w.c_str());
                            g_last_applied_title_w = desired_w;
                        }
                    }
                }
            }
        })) {
        std::lock_guard<std::mutex> lock(g_rt_mu);
        if (g_rt) okm_rt_reply_err(g_rt, req_id, -32002, "SRPG Studio STA thread busy/timed out", nullptr);
        return;
    }
    std::string raw = std::move(*out_raw);

    if (okm::extract_json_bool(raw, "ok", false)) {
        auto pos = raw.find("\"result\":");
        if (pos != std::string::npos) {
            std::string body = raw.substr(pos + 9);
            if (!body.empty() && body.back() == '}') body.pop_back();
            std::lock_guard<std::mutex> lock(g_rt_mu);
            if (g_rt) okm_rt_reply_ok(g_rt, req_id, body.c_str());
            return;
        }
    }
    int code = okm::extract_json_int(raw, "code", -32000);
    std::string msg = okm::extract_json_string(raw, "message");
    if (msg.empty()) msg = "SRPG agent dispatch failed";
    std::lock_guard<std::mutex> lock(g_rt_mu);
    if (g_rt) okm_rt_reply_err(g_rt, req_id, code, msg.c_str(), nullptr);
}

void worker_thread() {
    okm::write_early_hook_log("srpg", "worker_thread started");
    std::vector<char> buf(4096, '\0');
    int32_t rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    if (rc < 0) {
        buf.resize(static_cast<size_t>(-rc) + 1, '\0');
        rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    }
    if (rc != 0) {
        okm::write_early_hook_log("srpg", "boot config read failed rc=" + std::to_string(rc));
        return;
    }

    std::string boot_json(buf.data());
    g_pipe_name = okm::extract_json_string(boot_json, "pipeName");
    g_agent_js_path = okm::extract_json_string(boot_json, "runtimeDir");
    bool jp_locale = okm::extract_json_bool(boot_json, "jpLocale", false);

    std::string jp_summary;
    if (jp_locale) {
        okm::install_jp_locale_hooks(&jp_summary);
        okm::write_early_hook_log("srpg", jp_summary);
    }

    install_hooks();

    if (!g_pipe_name.empty()) {
        OkmRuntime* rt = okm_rt_connect(g_pipe_name.c_str(), on_rpc_request, nullptr);
        {
            std::lock_guard<std::mutex> lock(g_rt_mu);
            g_rt = rt;
        }
        if (rt) {
            std::string hello = "{\"engine\":\"srpg-studio\",\"pid\":" + std::to_string(GetCurrentProcessId()) + "}";
            okm_rt_notify(rt, "hook.ready", hello.c_str());
            if (!jp_summary.empty()) notify_log("info", jp_summary);
        }
    }

    while (g_running.load()) {
        Sleep(120);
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
