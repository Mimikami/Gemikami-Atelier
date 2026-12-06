#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <psapi.h>
#include "okm_common.hpp"
#include "okm_early_log.hpp"

#include <atomic>
#include <chrono>
#include <cstdio>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <vector>

namespace {

OkmRuntime* g_rt = nullptr;
std::mutex g_rt_mu;
std::atomic<bool> g_running{false};
HANDLE g_worker_thread = nullptr;
std::string g_pipe_name;
std::string g_agent_py_path;
std::atomic<bool> g_agent_loaded{false};
std::atomic<bool> g_ready_sent{false};

using PyObject = void;
using PyGILState_STATE = int;

struct PyApi {
    HMODULE mod = nullptr;
    int(__cdecl* IsInitialized)() = nullptr;
    PyGILState_STATE(__cdecl* GILState_Ensure)() = nullptr;
    void(__cdecl* GILState_Release)(PyGILState_STATE) = nullptr;
    int(__cdecl* Run_SimpleString)(const char*) = nullptr;
    PyObject*(__cdecl* Import_AddModule)(const char*) = nullptr;
    PyObject*(__cdecl* Module_GetDict)(PyObject*) = nullptr;
    PyObject*(__cdecl* Dict_GetItemString)(PyObject*, const char*) = nullptr;
    PyObject*(__cdecl* Object_CallFunctionObjArgs)(PyObject*, ...) = nullptr;
    PyObject*(__cdecl* Str_FromString)(const char*) = nullptr;
    const char*(__cdecl* Unicode_AsUTF8)(PyObject*) = nullptr;
    PyObject*(__cdecl* Unicode_AsUTF8String)(PyObject*) = nullptr;
    char*(__cdecl* Bytes_AsString)(PyObject*) = nullptr;
    void(__cdecl* DecRef)(PyObject*) = nullptr;
    void(__cdecl* Err_Clear)() = nullptr;
    bool resolved = false;
};

PyApi g_py;
std::mutex g_py_mu;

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

bool try_bind_python_module(HMODULE mod, const wchar_t* mod_name) {
    if (!mod) return false;
    auto is_init = reinterpret_cast<int(__cdecl*)()>(GetProcAddress(mod, "Py_IsInitialized"));
    auto gil_ensure = reinterpret_cast<PyGILState_STATE(__cdecl*)()>(GetProcAddress(mod, "PyGILState_Ensure"));
    auto gil_release = reinterpret_cast<void(__cdecl*)(PyGILState_STATE)>(GetProcAddress(mod, "PyGILState_Release"));
    auto run_simple = reinterpret_cast<int(__cdecl*)(const char*)>(GetProcAddress(mod, "PyRun_SimpleString"));
    auto add_mod = reinterpret_cast<PyObject*(__cdecl*)(const char*)>(GetProcAddress(mod, "PyImport_AddModule"));
    auto mod_dict = reinterpret_cast<PyObject*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyModule_GetDict"));
    auto dict_get = reinterpret_cast<PyObject*(__cdecl*)(PyObject*, const char*)>(GetProcAddress(mod, "PyDict_GetItemString"));
    auto call_args = reinterpret_cast<PyObject*(__cdecl*)(PyObject*, ...)>(GetProcAddress(mod, "PyObject_CallFunctionObjArgs"));

    auto str_from = reinterpret_cast<PyObject*(__cdecl*)(const char*)>(GetProcAddress(mod, "PyUnicode_FromString"));
    if (!str_from) str_from = reinterpret_cast<PyObject*(__cdecl*)(const char*)>(GetProcAddress(mod, "PyUnicodeUCS2_FromString"));
    if (!str_from) str_from = reinterpret_cast<PyObject*(__cdecl*)(const char*)>(GetProcAddress(mod, "PyUnicodeUCS4_FromString"));
    if (!str_from) str_from = reinterpret_cast<PyObject*(__cdecl*)(const char*)>(GetProcAddress(mod, "PyString_FromString"));

    auto u_utf8 = reinterpret_cast<const char*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyUnicode_AsUTF8"));
    auto u_utf8_str = reinterpret_cast<PyObject*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyUnicode_AsUTF8String"));
    if (!u_utf8_str) u_utf8_str = reinterpret_cast<PyObject*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyUnicodeUCS2_AsUTF8String"));
    if (!u_utf8_str) u_utf8_str = reinterpret_cast<PyObject*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyUnicodeUCS4_AsUTF8String"));

    auto b_as_str = reinterpret_cast<char*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyBytes_AsString"));
    if (!b_as_str) b_as_str = reinterpret_cast<char*(__cdecl*)(PyObject*)>(GetProcAddress(mod, "PyString_AsString"));

    auto dec_ref = reinterpret_cast<void(__cdecl*)(PyObject*)>(GetProcAddress(mod, "Py_DecRef"));
    auto err_clear = reinterpret_cast<void(__cdecl*)()>(GetProcAddress(mod, "PyErr_Clear"));

    if (!is_init || !gil_ensure || !gil_release || !run_simple || !add_mod || !mod_dict || !dict_get ||
        !call_args || !str_from || !dec_ref || (!u_utf8 && !b_as_str)) {
        std::string missing;
        if (!is_init) missing += " Py_IsInitialized";
        if (!gil_ensure) missing += " PyGILState_Ensure";
        if (!run_simple) missing += " PyRun_SimpleString";
        if (!str_from) missing += " Str_FromString";
        if (!u_utf8 && !b_as_str) missing += " Unicode_AsUTF8/Bytes_AsString";
        if (!missing.empty()) {
            int n = WideCharToMultiByte(CP_UTF8, 0, mod_name ? mod_name : L"python", -1, nullptr, 0, nullptr, nullptr);
            std::string m_utf8(n > 0 ? static_cast<size_t>(n - 1) : 0, '\0');
            if (n > 1) WideCharToMultiByte(CP_UTF8, 0, mod_name, -1, m_utf8.data(), n, nullptr, nullptr);
            okm::write_early_hook_log("renpy", "skipping module " + m_utf8 + ", missing:" + missing);
        }
        return false;
    }

    g_py.mod = mod;
    g_py.IsInitialized = is_init;
    g_py.GILState_Ensure = gil_ensure;
    g_py.GILState_Release = gil_release;
    g_py.Run_SimpleString = run_simple;
    g_py.Import_AddModule = add_mod;
    g_py.Module_GetDict = mod_dict;
    g_py.Dict_GetItemString = dict_get;
    g_py.Object_CallFunctionObjArgs = call_args;
    g_py.Str_FromString = str_from;
    g_py.Unicode_AsUTF8 = u_utf8;
    g_py.Unicode_AsUTF8String = u_utf8_str;
    g_py.Bytes_AsString = b_as_str;
    g_py.DecRef = dec_ref;
    g_py.Err_Clear = err_clear;
    g_py.resolved = true;
    int n = WideCharToMultiByte(CP_UTF8, 0, mod_name ? mod_name : L"python", -1, nullptr, 0, nullptr, nullptr);
    std::string m_utf8(n > 0 ? static_cast<size_t>(n - 1) : 0, '\0');
    if (n > 1) WideCharToMultiByte(CP_UTF8, 0, mod_name, -1, m_utf8.data(), n, nullptr, nullptr);
    okm::write_early_hook_log("renpy", "bound Python C API from " + m_utf8);
    notify_log("info", "Bound Python C API from " + m_utf8);
    return true;
}

bool ensure_python_resolved() {
    if (g_py.resolved) return true;
    HMODULE mods[1024]{};
    DWORD needed = 0;
    if (!EnumProcessModules(GetCurrentProcess(), mods, sizeof(mods), &needed)) {
        return false;
    }
    size_t count = (std::min)(static_cast<size_t>(needed / sizeof(HMODULE)), sizeof(mods) / sizeof(HMODULE));
    for (size_t i = 0; i < count; ++i) {
        wchar_t name[MAX_PATH]{};
        if (GetModuleBaseNameW(GetCurrentProcess(), mods[i], name, MAX_PATH)) {
            for (wchar_t* p = name; *p; ++p) *p = static_cast<wchar_t>(towlower(*p));
            if (wcsstr(name, L"python") != nullptr && try_bind_python_module(mods[i], name)) {
                return true;
            }
        }
    }
    return false;
}

std::string py_obj_to_utf8(PyObject* obj) {
    if (!obj) return {};
    if (g_py.Unicode_AsUTF8) {
        const char* p = g_py.Unicode_AsUTF8(obj);
        if (p) return std::string(p);
        if (g_py.Err_Clear) g_py.Err_Clear();
    }
    if (g_py.Bytes_AsString) {
        const char* raw = g_py.Bytes_AsString(obj);
        if (raw) return std::string(raw);
        if (g_py.Err_Clear) g_py.Err_Clear();
        if (g_py.Unicode_AsUTF8String) {
            PyObject* b = g_py.Unicode_AsUTF8String(obj);
            if (b) {
                const char* s = g_py.Bytes_AsString(b);
                std::string out = s ? std::string(s) : std::string();
                g_py.DecRef(b);
                return out;
            }
            if (g_py.Err_Clear) g_py.Err_Clear();
        }
    }
    return {};
}

bool load_renpy_agent_under_gil() {
    if (g_agent_loaded.load()) return true;
    if (g_agent_py_path.empty()) {
        okm::write_early_hook_log("renpy", "g_agent_py_path is empty");
        return false;
    }
    std::string script = read_text_file(g_agent_py_path);
    if (script.empty()) {
        okm::write_early_hook_log("renpy", "failed to read agent script: " + g_agent_py_path);
        return false;
    }

    std::lock_guard<std::mutex> py_lock(g_py_mu);
    if (!g_py.resolved || !g_py.IsInitialized()) return false;
    PyGILState_STATE gil = g_py.GILState_Ensure();

    int rc = g_py.Run_SimpleString(script.c_str());
    if (rc != 0) {
        okm::write_early_hook_log("renpy", "PyRun_SimpleString failed rc=" + std::to_string(rc));
        if (g_py.Err_Clear) g_py.Err_Clear();
    }
    PyObject* main_mod = g_py.Import_AddModule("__main__");
    PyObject* main_dict = main_mod ? g_py.Module_GetDict(main_mod) : nullptr;
    PyObject* fn_ready = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_ready_info") : nullptr;
    PyObject* fn_disp = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_dispatch") : nullptr;
    bool ok = (rc == 0 && fn_ready != nullptr && fn_disp != nullptr);
    g_py.GILState_Release(gil);
    if (ok) {
        g_agent_loaded.store(true);
        okm::write_early_hook_log("renpy", "loaded renpy_agent.py into __main__");
    }
    return ok;
}

bool call_py_is_ready() {
    std::lock_guard<std::mutex> py_lock(g_py_mu);
    if (!g_py.resolved || !g_py.IsInitialized()) return false;
    PyGILState_STATE gil = g_py.GILState_Ensure();
    bool ready = false;
    PyObject* main_mod = g_py.Import_AddModule("__main__");
    PyObject* main_dict = main_mod ? g_py.Module_GetDict(main_mod) : nullptr;
    PyObject* fn = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_is_ready") : nullptr;
    if (fn) {
        PyObject* ret = g_py.Object_CallFunctionObjArgs(fn, nullptr);
        if (ret) {
            ready = (py_obj_to_utf8(ret) == "1");
            g_py.DecRef(ret);
        } else if (g_py.Err_Clear) {
            g_py.Err_Clear();
        }
    } else {
        ready = true;
    }
    g_py.GILState_Release(gil);
    return ready;
}

std::string call_py_ready_info() {
    std::lock_guard<std::mutex> py_lock(g_py_mu);
    if (!g_py.resolved || !g_py.IsInitialized()) return {};
    PyGILState_STATE gil = g_py.GILState_Ensure();
    std::string result;
    PyObject* main_mod = g_py.Import_AddModule("__main__");
    PyObject* main_dict = main_mod ? g_py.Module_GetDict(main_mod) : nullptr;
    PyObject* fn = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_ready_info") : nullptr;
    if (fn) {
        PyObject* ret = g_py.Object_CallFunctionObjArgs(fn, nullptr);
        if (ret) {
            result = py_obj_to_utf8(ret);
            g_py.DecRef(ret);
        } else if (g_py.Err_Clear) {
            g_py.Err_Clear();
        }
    }
    g_py.GILState_Release(gil);
    return result;
}

std::string call_py_dispatch(const std::string& method, const std::string& params_json) {
    std::lock_guard<std::mutex> py_lock(g_py_mu);
    if (!g_py.resolved || !g_py.IsInitialized()) {
        return "{\"ok\":false,\"code\":-32000,\"message\":\"Python runtime not ready\"}";
    }
    PyGILState_STATE gil = g_py.GILState_Ensure();
    std::string out;
    PyObject* main_mod = g_py.Import_AddModule("__main__");
    PyObject* main_dict = main_mod ? g_py.Module_GetDict(main_mod) : nullptr;
    PyObject* fn = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_dispatch") : nullptr;
    if (!fn) {
        g_py.GILState_Release(gil);
        return "{\"ok\":false,\"code\":-32000,\"message\":\"renpy_agent not loaded\"}";
    }
    PyObject* arg1 = g_py.Str_FromString(method.c_str());
    PyObject* arg2 = g_py.Str_FromString(params_json.c_str());
    PyObject* ret = (arg1 && arg2) ? g_py.Object_CallFunctionObjArgs(fn, arg1, arg2, nullptr) : nullptr;
    if (arg1) g_py.DecRef(arg1);
    if (arg2) g_py.DecRef(arg2);
    if (ret) {
        out = py_obj_to_utf8(ret);
        g_py.DecRef(ret);
    } else if (g_py.Err_Clear) {
        g_py.Err_Clear();
    }
    g_py.GILState_Release(gil);
    if (out.empty()) {
        return "{\"ok\":false,\"code\":-32000,\"message\":\"Empty response from renpy_agent\"}";
    }
    return out;
}

void tick_py_locks() {
    if (!g_agent_loaded.load() || !g_py.resolved) return;
    std::lock_guard<std::mutex> py_lock(g_py_mu);
    if (!g_py.IsInitialized()) return;
    PyGILState_STATE gil = g_py.GILState_Ensure();
    PyObject* main_mod = g_py.Import_AddModule("__main__");
    PyObject* main_dict = main_mod ? g_py.Module_GetDict(main_mod) : nullptr;
    PyObject* fn = main_dict ? g_py.Dict_GetItemString(main_dict, "__okm_renpy_tick_locks") : nullptr;
    if (fn) {
        PyObject* ret = g_py.Object_CallFunctionObjArgs(fn, nullptr);
        if (ret) g_py.DecRef(ret);
        else if (g_py.Err_Clear) g_py.Err_Clear();
    }
    g_py.GILState_Release(gil);
}

void on_rpc_request(int64_t req_id, const char* method, const char* params_json, void* /*user_data*/) {
    std::string m = method ? method : "";
    std::string p = params_json ? params_json : "{}";

    if (m == "session.ping" && !g_agent_loaded.load()) {
        okm_rt_reply_ok(g_rt, req_id, "{\"uptimeMs\":0,\"inBattle\":false}");
        return;
    }

    std::string raw = call_py_dispatch(m, p);
    bool is_ok = okm::extract_json_bool(raw, "ok", false);
    if (is_ok) {
        auto pos = raw.find("\"result\":");
        if (pos != std::string::npos) {
            std::string body = raw.substr(pos + 9);
            if (!body.empty() && body.back() == '}') body.pop_back();
            okm_rt_reply_ok(g_rt, req_id, body.c_str());
            return;
        }
    }
    int code = okm::extract_json_int(raw, "code", -32000);
    std::string msg = okm::extract_json_string(raw, "message");
    if (msg.empty()) msg = "Ren'Py agent dispatch error";
    okm_rt_reply_err(g_rt, req_id, code, msg.c_str(), nullptr);
}

void worker_thread() {
    okm::write_early_hook_log("renpy", "worker_thread started");
    std::vector<char> buf(4096, '\0');
    int32_t rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    if (rc < 0) {
        buf.resize(static_cast<size_t>(-rc) + 1, '\0');
        rc = okm_rt_read_boot_config(GetCurrentProcessId(), buf.data(), buf.size());
    }
    if (rc != 0) {
        okm::write_early_hook_log("renpy", "boot config read failed rc=" + std::to_string(rc));
        return;
    }

    std::string boot_json(buf.data());
    g_pipe_name = okm::extract_json_string(boot_json, "pipeName");
    g_agent_py_path = okm::extract_json_string(boot_json, "runtimeDir");

    if (!g_pipe_name.empty()) {
        OkmRuntime* rt = okm_rt_connect(g_pipe_name.c_str(), on_rpc_request, nullptr);
        {
            std::lock_guard<std::mutex> lock(g_rt_mu);
            g_rt = rt;
        }
        if (rt) {
            std::string hello = "{\"engine\":\"renpy\",\"pid\":" + std::to_string(GetCurrentProcessId()) + "}";
            okm_rt_notify(rt, "hook.ready", hello.c_str());
        }
    }

    int tick_counter = 0;
    while (g_running.load()) {
        if (!g_ready_sent.load()) {
            if (ensure_python_resolved() && g_py.IsInitialized()) {
                if (load_renpy_agent_under_gil()) {
                    if (call_py_is_ready() || tick_counter >= 125) {
                        std::string ready_json = call_py_ready_info();
                        if (!ready_json.empty()) {
                            std::lock_guard<std::mutex> lock(g_rt_mu);
                            if (g_rt) {
                                okm_rt_notify(g_rt, "session.ready", ready_json.c_str());
                                g_ready_sent.store(true);
                                okm::write_early_hook_log("renpy", "sent session.ready");
                            }
                        }
                    }
                }
            } else if (tick_counter == 120) {
                notify_log("warn", "Still waiting for Python DLL initialization in Ren'Py process...");
            }
        } else {
            tick_py_locks();
        }
        ++tick_counter;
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
    }
    return TRUE;
}
