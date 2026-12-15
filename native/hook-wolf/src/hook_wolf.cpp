#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <cwctype>
#include <deque>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>
#include "aob_scanner.hpp"
#include "okm_early_log.hpp"
#include "okm_jp_locale.hpp"

namespace {

struct WolfPatternSpec {
    std::string aob;
    int32_t offset = 0;
    std::string type;
};

struct WolfDbLayout {
    uint32_t types_off = 0x14;
    uint32_t project_types_off = 0x20;
    uint32_t type_stride = 0x54;
    uint32_t row_stride = 0x24;
    uint32_t project_type_stride = 0xE8;
    uint32_t type_name_off = 0x00;
    uint32_t data_names_off = 0x60;
    uint32_t field_names_off = 0x78;
    uint32_t common_vars_off = 0x14;
    uint32_t string_vars_off = 0x20;
};

struct WolfSigSpec {
    std::string target_version;
    std::string pe_timestamp;
    WolfPatternSpec main_loop_tick;
    WolfPatternSpec db_manager_ptr;
    WolfPatternSpec common_vars_base;
    WolfPatternSpec sys_db_ptr;
    WolfPatternSpec user_db_ptr;
    WolfPatternSpec cdata_db_ptr;
    WolfPatternSpec var_mgr_ptr;
    WolfDbLayout db_layout;
    uint32_t gold_var_index = 0;
};

struct MemCandidate {
    uintptr_t addr = 0;
    int32_t prev_value = 0;
};

struct WolfLockRule {
    std::string id;
    std::string target_kind; // currency | variable | wolfCell | memAddr
    uint32_t index = 0;
    std::string db_kind;
    uint32_t type_index = 0;
    uint32_t data_index = 0;
    uint32_t field_index = 0;
    uintptr_t mem_addr = 0;
    std::string mode = "exact"; // exact | min | max
    int32_t value = 0;
    bool enabled = true;
};

OkmRuntime* g_runtime = nullptr;
HMODULE g_self_module = nullptr;
std::mutex g_rt_mutex;
std::mutex g_state_mutex;
std::atomic<bool> g_running{false};
HANDLE g_lock_thread = nullptr;

uint32_t g_pe_timestamp = 0;
std::string g_matched_signature;
uintptr_t g_common_vars_slot = 0;
uintptr_t g_bound_common_vars_base = 0;
uintptr_t g_db_manager_addr = 0;
uintptr_t g_sys_db_addr = 0;
uintptr_t g_user_db_addr = 0;
uintptr_t g_cdata_db_addr = 0;
uintptr_t g_var_mgr_addr = 0;
WolfDbLayout g_db_layout{};
bool g_layout_calibrated = false;
uint32_t g_gold_var_index = 0;
bool g_god_mode = false;
auto g_start_time = std::chrono::steady_clock::now();

std::vector<MemCandidate> g_candidates;
std::vector<WolfLockRule> g_locks;

// Save redirection state (only active when saveRedirectDir is set in BootConfig)
bool g_save_hooks_installed = false;
std::wstring g_save_game_dir_lower;
std::wstring g_save_game_dir_w;
std::wstring g_save_orig_dir_w;
std::wstring g_save_redirect_dir_w;
std::wstring g_save_redirect_dir_lower;
std::wstring g_save_redirect_vol_rel_lower;
std::wstring g_save_orig_vol_rel_w;
std::string g_save_redirect_dir_utf8;

// Translation state (DB replacement + WOLF Parse/StrDraw hooks + GDI font + window title)
std::mutex g_trans_mu;
std::atomic<bool> g_trans_enabled{false};
std::atomic<bool> g_trans_capture{false};
size_t g_trans_max_captured = 2000;
std::unordered_map<std::string, std::string> g_trans_dict;
std::unordered_map<std::wstring, std::wstring> g_trans_dict_w;
std::unordered_set<std::wstring> g_trans_outputs_w;
std::unordered_set<std::string> g_trans_outputs_raw;
std::unordered_set<std::string> g_trans_output_sigs;
std::deque<std::pair<std::string, std::string>> g_trans_captured;
std::unordered_set<std::string> g_trans_captured_set;
std::atomic<uint64_t> g_trans_hits{0};
std::atomic<uint64_t> g_trans_misses{0};
std::string g_wolf_game_dir_utf8;

struct SavedMsvcString {
    uint8_t orig_hdr[24]{};
    std::string orig_raw;
    std::string orig_utf8;
    bool use_cp932 = false;
    bool used_assign = false;
};
std::unordered_map<uintptr_t, SavedMsvcString> g_db_saved_strings;
std::unordered_map<std::string, std::vector<uintptr_t>> g_ram_str_addrs;
bool g_exe_uses_process_heap = true;

// Window title state
std::mutex g_title_mu;
HWND g_main_hwnd = nullptr;
std::string g_orig_title_utf8;
std::wstring g_orig_title_w;
std::wstring g_last_applied_title_w;

// GDI font unification hooks
using CreateFontW_t = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCWSTR);
using CreateFontA_t = HFONT(WINAPI*)(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, LPCSTR);
using CreateFontIndirectW_t = HFONT(WINAPI*)(const LOGFONTW*);
using CreateFontIndirectA_t = HFONT(WINAPI*)(const LOGFONTA*);
using GetGlyphOutlineW_t = DWORD(WINAPI*)(HDC, UINT, UINT, LPGLYPHMETRICS, DWORD, LPVOID, const MAT2*);
using TextOutW_t = BOOL(WINAPI*)(HDC, int, int, LPCWSTR, int);
CreateFontW_t g_orig_CreateFontW = nullptr;
CreateFontA_t g_orig_CreateFontA = nullptr;
CreateFontIndirectW_t g_orig_CreateFontIndirectW = nullptr;
CreateFontIndirectA_t g_orig_CreateFontIndirectA_wf = nullptr;
GetGlyphOutlineW_t g_orig_GetGlyphOutlineW = nullptr;
TextOutW_t g_orig_TextOutW = nullptr;
std::mutex g_yahei_font_mu;
std::unordered_map<uint64_t, HFONT> g_yahei_font_cache;

using SetWindowTextW_t = BOOL(WINAPI*)(HWND, LPCWSTR);
using SetWindowTextA_t = BOOL(WINAPI*)(HWND, LPCSTR);
SetWindowTextW_t g_orig_SetWindowTextW = nullptr;
SetWindowTextA_t g_orig_SetWindowTextA = nullptr;

// Win32 TLS re-entrancy guards (safe on all OS threads, avoids static thread_local TLS issues)
DWORD g_tls_in_save = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_title = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_dx = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_parse = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_strdraw = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_glyph = TLS_OUT_OF_INDEXES;
DWORD g_tls_in_textout = TLS_OUT_OF_INDEXES;

inline bool tls_flag_is_set(DWORD slot) {
    if (slot == TLS_OUT_OF_INDEXES) return false;
    DWORD err = GetLastError();
    bool set = (TlsGetValue(slot) != nullptr);
    SetLastError(err);
    return set;
}

struct TlsGuard {
    DWORD slot;
    bool entered = false;
    explicit TlsGuard(DWORD s) : slot(s) {
        if (slot == TLS_OUT_OF_INDEXES) { entered = true; return; }
        DWORD err = GetLastError();
        if (TlsGetValue(slot) == nullptr) {
            TlsSetValue(slot, reinterpret_cast<LPVOID>(1));
            entered = true;
        }
        SetLastError(err);
    }
    ~TlsGuard() {
        if (entered && slot != TLS_OUT_OF_INDEXES) {
            DWORD err = GetLastError();
            TlsSetValue(slot, nullptr);
            SetLastError(err);
        }
    }
};

// WOLF high-level text hooks (WolfParseSpecialChars + CStrDraw::Draw) & DXLib FileRead_* (x86)
#if defined(_M_IX86)
using WolfStrAssignCStr_t = void(__thiscall*)(void*, const char*);
using WolfStrAssignCStrLen_t = void(__thiscall*)(void*, const char*, size_t);
using WolfResetText_t = void(__thiscall*)(void*);
using DxFileReadOpenLtcg_t = int(__fastcall*)(const char*);
using DxFileReadSizeLtcg_t = int64_t(__fastcall*)(const char*);
using DxFileReadCloseLtcg_t = int(__fastcall*)(int);
#else
using WolfStrAssignCStr_t = void(*)(void*, const char*);
using WolfStrAssignCStrLen_t = void(*)(void*, const char*, size_t);
using WolfResetText_t = void(*)(void*);
#endif
using DxFileReadOpen_t = int(__cdecl*)(const char*, int);
using DxFileReadSize_t = int64_t(__cdecl*)(const char*);
using DxFileReadRead_t = int(__cdecl*)(void*, int, int);
using DxFileReadClose_t = int(__cdecl*)(int);

uintptr_t g_wolf_parse_fn = 0;
uint32_t g_wolf_parse_str_off = 0x20;
void* g_orig_wolf_parse = nullptr;
std::atomic<bool> g_wolf_parse_installed{false};

uintptr_t g_wolf_strdraw_fn = 0;
void* g_orig_wolf_strdraw = nullptr;
std::atomic<bool> g_wolf_strdraw_installed{false};

uintptr_t g_wolf_reset_text_fn = 0;
bool g_wolf_reset_has_disp_fields = false;

uintptr_t g_wolf_str_assign_cstr = 0;
bool g_wolf_str_assign_takes_len = false;
uintptr_t g_wolf_charcode_addr = 0;
uintptr_t g_common_events_addr = 0;
uintptr_t g_data_prefix_addr = 0;
DxFileReadOpen_t g_dx_fileread_open = nullptr;
DxFileReadSize_t g_dx_fileread_size = nullptr;
DxFileReadRead_t g_dx_fileread_read = nullptr;
DxFileReadClose_t g_dx_fileread_close = nullptr;
bool g_dx_fileread_ltcg = false;
std::mutex g_dx_fs_mu;

struct StrDrawPatch {
    std::string orig_raw;
    std::string applied_raw;
};
struct ParseHitRecord {
    std::string sig;
    std::vector<std::string> frags;
    size_t nl_count = 0;
    bool has_dynamic = false;
};
struct ParseMissRecord {
    std::string sig;
    std::vector<std::string> frags;
    std::string raw_u8;
    bool has_dynamic = false;
    size_t nl_count = 0;
};

std::mutex g_strdraw_mu;
std::unordered_map<uintptr_t, StrDrawPatch> g_strdraw_orig;
std::deque<ParseHitRecord> g_recent_parse_hits;
std::deque<ParseMissRecord> g_recent_parse_misses;
std::atomic<uint32_t> g_parse_diag_count{0};
std::atomic<uint32_t> g_strdraw_diag_count{0};
std::string g_wolf_hooks_diag_msg;

// DXLib DrawStringToHandleToZBuffer_WCHAR_T fallback hook state (x86, only used if WOLF hooks unavailable)
void* g_orig_dx_draw_string_w = nullptr;
uintptr_t g_dx_draw_target = 0;
uint32_t g_dx_str_off = 0x20;
uint32_t g_dx_len_off = 0x3C;
std::atomic<bool> g_dx_hook_installed{false};
std::atomic<bool> g_dx_stack_calibrated{false};
std::atomic<uint32_t> g_dx_diag_count{0};
std::string g_dx_diag_msg;
std::mutex g_dx_cal_mu;
std::unordered_map<uint32_t, std::pair<int, uint32_t>> g_dx_cal_votes;
std::mutex g_dx_tr_ring_mu;
std::wstring g_dx_tr_ring[8];
size_t g_dx_tr_ring_idx = 0;

std::string sanitize_utf8(const std::string& s) {
    std::string out;
    out.reserve(s.size());
    size_t i = 0;
    const size_t n = s.size();
    while (i < n) {
        unsigned char c = static_cast<unsigned char>(s[i]);
        if (c < 0x80) {
            out.push_back(static_cast<char>(c));
            ++i;
        } else if ((c & 0xE0) == 0xC0 && i + 1 < n &&
                   (static_cast<unsigned char>(s[i + 1]) & 0xC0) == 0x80 && c >= 0xC2) {
            out.push_back(s[i]);
            out.push_back(s[i + 1]);
            i += 2;
        } else if ((c & 0xF0) == 0xE0 && i + 2 < n &&
                   (static_cast<unsigned char>(s[i + 1]) & 0xC0) == 0x80 &&
                   (static_cast<unsigned char>(s[i + 2]) & 0xC0) == 0x80) {
            out.push_back(s[i]);
            out.push_back(s[i + 1]);
            out.push_back(s[i + 2]);
            i += 3;
        } else if ((c & 0xF8) == 0xF0 && i + 3 < n &&
                   (static_cast<unsigned char>(s[i + 1]) & 0xC0) == 0x80 &&
                   (static_cast<unsigned char>(s[i + 2]) & 0xC0) == 0x80 &&
                   (static_cast<unsigned char>(s[i + 3]) & 0xC0) == 0x80 && c <= 0xF4) {
            out.push_back(s[i]);
            out.push_back(s[i + 1]);
            out.push_back(s[i + 2]);
            out.push_back(s[i + 3]);
            i += 4;
        } else {
            out.push_back('?');
            ++i;
        }
    }
    return out;
}

std::string json_escape(const std::string& s) {
    std::string clean = sanitize_utf8(s);
    std::string out;
    out.reserve(clean.size() + 8);
    for (unsigned char uc : clean) {
        switch (uc) {
            case '"': out += "\\\""; break;
            case '\\': out += "\\\\"; break;
            case '\n': out += "\\n"; break;
            case '\r': out += "\\r"; break;
            case '\t': out += "\\t"; break;
            default:
                if (uc < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned>(uc));
                    out += buf;
                } else {
                    out.push_back(static_cast<char>(uc));
                }
                break;
        }
    }
    return out;
}

std::string hex_ptr(uintptr_t addr) {
    if (addr == 0) return "0x0";
    std::ostringstream oss;
    oss << "0x" << std::uppercase << std::hex << addr;
    return oss.str();
}

std::string hex_u32(uint32_t v) {
    std::ostringstream oss;
    oss << "0x" << std::uppercase << std::hex;
    oss.width(8);
    oss.fill('0');
    oss << v;
    return oss.str();
}

uintptr_t parse_hex_or_dec(const std::string& s) {
    if (s.empty()) return 0;
    char* end = nullptr;
    unsigned long long val = std::strtoull(s.c_str(), &end, 0);
    if (!end || *end != '\0') return 0;
    return static_cast<uintptr_t>(val);
}

uint32_t parse_u32_field(const std::string& blk, const std::string& key, uint32_t fallback) {
    std::string s = okm::extract_json_string(blk, key);
    if (s.empty()) return fallback;
    char* end = nullptr;
    unsigned long val = std::strtoul(s.c_str(), &end, 0);
    if (!end || *end != '\0') return fallback;
    return static_cast<uint32_t>(val);
}

void notify_log(const std::string& level, const std::string& msg) {
    std::lock_guard<std::mutex> lock(g_rt_mutex);
    if (!g_runtime) return;
    std::string params = "{\"level\":\"" + json_escape(level) +
                         "\",\"message\":\"" + json_escape(msg) + "\"}";
    okm_rt_notify(g_runtime, "log", params.c_str());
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

bool g_jp_locale_active = false;

std::wstring acp_to_wide(const std::string& s) {
    if (s.empty()) return {};
    UINT cp = g_jp_locale_active ? 932u : CP_ACP;
    int len = MultiByteToWideChar(cp, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (len <= 0) return {};
    std::wstring out(static_cast<size_t>(len), L'\0');
    MultiByteToWideChar(cp, 0, s.data(), static_cast<int>(s.size()), out.data(), len);
    return out;
}

std::string wide_to_acp(const std::wstring& w) {
    if (w.empty()) return {};
    UINT cp = g_jp_locale_active ? 932u : CP_ACP;
    int len = WideCharToMultiByte(cp, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return {};
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(cp, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
    return out;
}

bool is_valid_utf8(const std::string& raw) {
    if (raw.empty()) return true;
    for (unsigned char c : raw) {
        if (c >= 0x80) {
            return MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, raw.data(),
                                       static_cast<int>(raw.size()), nullptr, 0) > 0;
        }
    }
    return true;
}

std::string wolf_bytes_to_utf8(const std::string& raw) {
    if (raw.empty()) return {};
    if (is_valid_utf8(raw)) return raw;
    int wlen = MultiByteToWideChar(932, 0, raw.data(), static_cast<int>(raw.size()), nullptr, 0);
    if (wlen <= 0) return sanitize_utf8(raw);
    std::wstring w(static_cast<size_t>(wlen), L'\0');
    MultiByteToWideChar(932, 0, raw.data(), static_cast<int>(raw.size()), w.data(), wlen);
    std::string utf8 = wide_to_utf8(w);
    return utf8.empty() ? sanitize_utf8(raw) : sanitize_utf8(utf8);
}

std::string utf8_to_cp932(const std::string& utf8) {
    if (utf8.empty()) return {};
    std::wstring w = utf8_to_wide(utf8);
    if (w.empty()) return utf8;
    int len = WideCharToMultiByte(932, 0, w.data(), static_cast<int>(w.size()), nullptr, 0, nullptr, nullptr);
    if (len <= 0) return utf8;
    std::string out(static_cast<size_t>(len), '\0');
    WideCharToMultiByte(932, 0, w.data(), static_cast<int>(w.size()), out.data(), len, nullptr, nullptr);
    return out;
}

std::string extract_object_block(const std::string& json, const std::string& key) {
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return {};
    auto brace = json.find('{', pos + needle.size());
    if (brace == std::string::npos) return {};
    int depth = 0;
    bool in_str = false;
    for (size_t i = brace; i < json.size(); ++i) {
        char c = json[i];
        if (c == '"' && (i == 0 || json[i - 1] != '\\')) {
            in_str = !in_str;
            continue;
        }
        if (in_str) continue;
        if (c == '{') ++depth;
        else if (c == '}') {
            --depth;
            if (depth == 0) {
                return json.substr(brace, i - brace + 1);
            }
        }
    }
    return {};
}

WolfPatternSpec parse_pattern_spec(const std::string& patterns_block, const std::string& key) {
    WolfPatternSpec spec;
    std::string blk = extract_object_block(patterns_block, key);
    if (blk.empty()) return spec;
    spec.aob = okm::extract_json_string(blk, "aob");
    spec.offset = static_cast<int32_t>(okm::extract_json_int(blk, "offset", 0));
    spec.type = okm::extract_json_string(blk, "type");
    return spec;
}

bool parse_wolf_sig_file(const std::filesystem::path& p, WolfSigSpec& out) {
    std::ifstream ifs(p);
    if (!ifs) return false;
    std::ostringstream ss;
    ss << ifs.rdbuf();
    std::string json = ss.str();
    if (okm::extract_json_string(json, "engine") != "wolf-rpg") return false;
    out.target_version = okm::extract_json_string(json, "targetVersion");
    out.pe_timestamp = okm::extract_json_string(json, "peTimestamp");
    std::string patterns = extract_object_block(json, "patterns");
    out.main_loop_tick = parse_pattern_spec(patterns, "mainLoopTick");
    out.db_manager_ptr = parse_pattern_spec(patterns, "dbManagerPtr");
    out.common_vars_base = parse_pattern_spec(patterns, "commonVarsBase");
    out.sys_db_ptr = parse_pattern_spec(patterns, "sysDbPtr");
    out.user_db_ptr = parse_pattern_spec(patterns, "userDbPtr");
    out.cdata_db_ptr = parse_pattern_spec(patterns, "cDataBasePtr");
    out.var_mgr_ptr = parse_pattern_spec(patterns, "varMgrPtr");

    std::string layout = extract_object_block(json, "dbLayout");
    if (!layout.empty()) {
        out.db_layout.types_off = parse_u32_field(layout, "typesOffset", out.db_layout.types_off);
        out.db_layout.project_types_off = parse_u32_field(layout, "projectTypesOffset", out.db_layout.project_types_off);
        out.db_layout.type_stride = parse_u32_field(layout, "typeStride", out.db_layout.type_stride);
        out.db_layout.row_stride = parse_u32_field(layout, "rowStride", out.db_layout.row_stride);
        out.db_layout.project_type_stride = parse_u32_field(layout, "projectTypeStride", out.db_layout.project_type_stride);
        out.db_layout.type_name_off = parse_u32_field(layout, "typeNameOffset", out.db_layout.type_name_off);
        out.db_layout.data_names_off = parse_u32_field(layout, "dataNamesOffset", out.db_layout.data_names_off);
        out.db_layout.field_names_off = parse_u32_field(layout, "fieldNamesOffset", out.db_layout.field_names_off);
        out.db_layout.common_vars_off = parse_u32_field(layout, "commonVarsOffset", out.db_layout.common_vars_off);
        out.db_layout.string_vars_off = parse_u32_field(layout, "stringVarsOffset", out.db_layout.string_vars_off);
    }

    std::string offsets = extract_object_block(json, "offsets");
    int gvi = okm::extract_json_int(offsets, "goldVarIndex", 0);
    out.gold_var_index = gvi >= 0 ? static_cast<uint32_t>(gvi) : 0;
    return true;
}

std::vector<WolfSigSpec> load_sigs_from_path(const std::string& dir_or_file) {
    std::vector<WolfSigSpec> out;
    if (dir_or_file.empty()) return out;
    std::error_code ec;
    std::filesystem::path p(dir_or_file);
    if (std::filesystem::is_regular_file(p, ec)) {
        WolfSigSpec spec;
        if (parse_wolf_sig_file(p, spec)) out.push_back(spec);
        return out;
    }
    if (std::filesystem::is_directory(p, ec)) {
        for (const auto& entry : std::filesystem::directory_iterator(p, ec)) {
            if (!entry.is_regular_file(ec)) continue;
            auto path = entry.path();
            if (path.extension() != ".json") continue;
            if (path.filename() == "schema.json") continue;
            WolfSigSpec spec;
            if (parse_wolf_sig_file(path, spec)) out.push_back(spec);
        }
    }
    return out;
}

uintptr_t scan_and_resolve(HMODULE mod, const WolfPatternSpec& spec) {
    if (spec.aob.empty()) return 0;
    auto pat = okm::parse_aob_pattern(spec.aob);
    if (!pat) return 0;
    uintptr_t m = okm::scan_module_aob(mod, *pat);
    if (m == 0) return 0;
    return okm::resolve_aob_target(m, spec.offset, spec.type);
}

void scan_wolf_signatures(const std::string& runtime_dir) {
    HMODULE main_mod = GetModuleHandleW(nullptr);
    g_pe_timestamp = okm::get_module_pe_timestamp(main_mod);
    std::string pe_ts_hex = hex_u32(g_pe_timestamp);

    auto sigs = load_sigs_from_path(runtime_dir);
    auto equals_ci = [](const std::string& a, const std::string& b) {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            if (std::tolower(static_cast<unsigned char>(a[i])) !=
                std::tolower(static_cast<unsigned char>(b[i]))) {
                return false;
            }
        }
        return true;
    };

    std::stable_sort(sigs.begin(), sigs.end(), [&](const WolfSigSpec& a, const WolfSigSpec& b) {
        bool am = equals_ci(a.pe_timestamp, pe_ts_hex);
        bool bm = equals_ci(b.pe_timestamp, pe_ts_hex);
        return am && !bm;
    });

    int best_hits = 0;
    bool best_ts = false;
    for (const auto& sig : sigs) {
        bool ts_match = equals_ci(sig.pe_timestamp, pe_ts_hex);
        int hits = 0;

        uintptr_t sys_addr = scan_and_resolve(main_mod, sig.sys_db_ptr);
        if (sys_addr != 0) ++hits;
        uintptr_t usr_addr = scan_and_resolve(main_mod, sig.user_db_ptr);
        if (usr_addr != 0) ++hits;
        uintptr_t cdb_addr = scan_and_resolve(main_mod, sig.cdata_db_ptr);
        if (cdb_addr != 0) ++hits;
        uintptr_t vm_addr = scan_and_resolve(main_mod, sig.var_mgr_ptr);
        if (vm_addr != 0) ++hits;

        uintptr_t cv_addr = scan_and_resolve(main_mod, sig.common_vars_base);
        if (cv_addr != 0) ++hits;
        uintptr_t db_addr = scan_and_resolve(main_mod, sig.db_manager_ptr);
        if (db_addr != 0) ++hits;

        if (hits < 2 && !(hits >= 1 && ts_match)) {
            continue;
        }
        if (hits > best_hits || (hits == best_hits && ts_match && !best_ts)) {
            best_hits = hits;
            best_ts = ts_match;
            g_matched_signature = sig.target_version;
            g_sys_db_addr = sys_addr;
            g_user_db_addr = usr_addr;
            g_cdata_db_addr = cdb_addr;
            g_var_mgr_addr = vm_addr;
            g_db_layout = sig.db_layout;
            g_common_vars_slot = cv_addr;
            g_db_manager_addr = db_addr;
            g_gold_var_index = sig.gold_var_index;
        }
    }
}

void discover_wolf_dbs_universal() {
    HMODULE main_mod = GetModuleHandleW(nullptr);
    if (!main_mod) return;

    if (g_sys_db_addr == 0 || g_user_db_addr == 0 || g_cdata_db_addr == 0) {
        MODULEINFO mi{};
        if (GetModuleInformation(GetCurrentProcess(), main_mod, &mi, sizeof(mi))) {
            uintptr_t mod_start = reinterpret_cast<uintptr_t>(mi.lpBaseOfDll);
            uintptr_t mod_end = mod_start + static_cast<uintptr_t>(mi.SizeOfImage);
            HANDLE self = GetCurrentProcess();
            MEMORY_BASIC_INFORMATION mbi{};
            uintptr_t cur = mod_start;
            bool found_triple = false;

            // 1. Scan .text for universal WOLF 3.x self-pointer triple:
            //    C7 05 [C+0x10] [C]  C7 05 [C+0x08] [S]  C7 05 [C+0x0C] [U]
            while (!found_triple && cur < mod_end &&
                   VirtualQuery(reinterpret_cast<LPCVOID>(cur), &mbi, sizeof(mbi)) == sizeof(mbi)) {
                uintptr_t reg_start = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
                uintptr_t reg_end = reg_start + mbi.RegionSize;
                if (reg_end <= cur) break;
                bool exec = (mbi.State == MEM_COMMIT) &&
                            ((mbi.Protect & (PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY)) != 0) &&
                            ((mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) == 0);
                uintptr_t s_start = std::max(reg_start, mod_start);
                uintptr_t s_end = std::min(reg_end, mod_end);
                if (exec && s_end > s_start && (s_end - s_start) >= 30) {
                    constexpr size_t kChunk = 65536;
                    std::vector<uint8_t> buf(kChunk + 32);
                    uintptr_t pos = s_start;
                    while (!found_triple && pos < s_end) {
                        size_t to_read = std::min(kChunk + 30, static_cast<size_t>(s_end - pos));
                        SIZE_T got = 0;
                        if (ReadProcessMemory(self, reinterpret_cast<LPCVOID>(pos), buf.data(), to_read, &got) && got >= 30) {
                            size_t limit = static_cast<size_t>(got) - 30;
                            for (size_t i = 0; i <= limit; ++i) {
                                if (buf[i] == 0xC7 && buf[i + 1] == 0x05 &&
                                    buf[i + 10] == 0xC7 && buf[i + 11] == 0x05 &&
                                    buf[i + 20] == 0xC7 && buf[i + 21] == 0x05) {
                                    uint32_t dst1 = 0, imm1 = 0, dst2 = 0, imm2 = 0, dst3 = 0, imm3 = 0;
                                    std::memcpy(&dst1, buf.data() + i + 2, 4);
                                    std::memcpy(&imm1, buf.data() + i + 6, 4);
                                    std::memcpy(&dst2, buf.data() + i + 12, 4);
                                    std::memcpy(&imm2, buf.data() + i + 16, 4);
                                    std::memcpy(&dst3, buf.data() + i + 22, 4);
                                    std::memcpy(&imm3, buf.data() + i + 26, 4);
                                    if (imm1 >= mod_start && imm1 < mod_end &&
                                        dst1 == imm1 + 0x10 && dst2 == imm1 + 0x08 && dst3 == imm1 + 0x0C) {
                                        g_cdata_db_addr = static_cast<uintptr_t>(imm1);
                                        g_sys_db_addr = static_cast<uintptr_t>(imm2);
                                        g_user_db_addr = static_cast<uintptr_t>(imm3);
                                        found_triple = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if (pos + kChunk >= s_end) break;
                        pos += kChunk;
                    }
                }
                cur = reg_end;
            }

            // 2. Fallback: scan module RW .data pages for {SysDB, UserDB, CDataBase} self-pointer triple
            if (!found_triple) {
                cur = mod_start;
                while (!found_triple && cur < mod_end &&
                       VirtualQuery(reinterpret_cast<LPCVOID>(cur), &mbi, sizeof(mbi)) == sizeof(mbi)) {
                    uintptr_t reg_start = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
                    uintptr_t reg_end = reg_start + mbi.RegionSize;
                    if (reg_end <= cur) break;
                    bool rw = (mbi.State == MEM_COMMIT) &&
                              ((mbi.Protect & (PAGE_READWRITE | PAGE_WRITECOPY)) != 0) &&
                              ((mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) == 0);
                    uintptr_t s_start = std::max(reg_start, mod_start);
                    uintptr_t s_end = std::min(reg_end, mod_end);
                    if (rw && s_end > s_start && (s_end - s_start) >= 0x20) {
                        std::vector<uint8_t> data_buf(static_cast<size_t>(s_end - s_start));
                        SIZE_T got = 0;
                        if (ReadProcessMemory(self, reinterpret_cast<LPCVOID>(s_start), data_buf.data(), data_buf.size(), &got) && got >= 0x20) {
                            for (size_t off = 0; off + 0x20 <= got; off += 4) {
                                uint32_t kind = 0, p_sys = 0, p_usr = 0, p_cdb = 0;
                                std::memcpy(&kind, data_buf.data() + off + 0x04, 4);
                                std::memcpy(&p_sys, data_buf.data() + off + 0x08, 4);
                                std::memcpy(&p_usr, data_buf.data() + off + 0x0C, 4);
                                std::memcpy(&p_cdb, data_buf.data() + off + 0x10, 4);
                                uintptr_t self_va = s_start + off;
                                if (kind == 1 && static_cast<uintptr_t>(p_cdb) == self_va &&
                                    p_sys >= mod_start && p_sys < mod_end &&
                                    p_usr >= mod_start && p_usr < mod_end) {
                                    int32_t sk = -1, uk = -1;
                                    if (okm::safe_read_i32(static_cast<uintptr_t>(p_sys) + 4, sk) && sk == 2 &&
                                        okm::safe_read_i32(static_cast<uintptr_t>(p_usr) + 4, uk) && uk == 0) {
                                        g_sys_db_addr = static_cast<uintptr_t>(p_sys);
                                        g_user_db_addr = static_cast<uintptr_t>(p_usr);
                                        g_cdata_db_addr = self_va;
                                        found_triple = true;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    cur = reg_end;
                }
            }
        }
    }

    if (g_var_mgr_addr == 0) {
        WolfPatternSpec vm_spec{"68 40 54 89 00 B9 ?? ?? ?? ?? E8", 6, "deref32"};
        g_var_mgr_addr = scan_and_resolve(main_mod, vm_spec);
    }

    if (g_matched_signature.empty() &&
        (g_sys_db_addr != 0 || g_user_db_addr != 0 || g_cdata_db_addr != 0)) {
        g_matched_signature = "3.x-auto";
    }
}

bool calibrate_db_layout_from_ram() {
    if (g_layout_calibrated) return true;
    uintptr_t dbs[3] = {g_user_db_addr, g_cdata_db_addr, g_sys_db_addr};
    constexpr uint32_t kCandidateStrides[] = {0x20, 0x54, 0x24, 0x28, 0x50, 0x58, 0x60};

    for (uintptr_t db_base : dbs) {
        if (db_base == 0) continue;
        uint32_t t_ptrs[2] = {0, 0};
        if (!okm::safe_read_bytes(db_base + g_db_layout.types_off, t_ptrs, sizeof(t_ptrs))) continue;
        if (t_ptrs[0] == 0 || t_ptrs[1] <= t_ptrs[0]) continue;
        uint32_t t_bytes = t_ptrs[1] - t_ptrs[0];
        if (t_bytes > 4 * 1024 * 1024) continue;

        for (uint32_t stride : kCandidateStrides) {
            if (t_bytes % stride != 0) continue;
            uint32_t t_cnt = t_bytes / stride;
            if (t_cnt == 0 || t_cnt > 4096) continue;

            bool valid = true;
            uint32_t check_n = std::min<uint32_t>(t_cnt, 4);
            for (uint32_t i = 0; i < check_n; ++i) {
                uintptr_t tp = static_cast<uintptr_t>(t_ptrs[0]) + static_cast<uintptr_t>(i) * stride;
                uint32_t ft[2] = {0, 0};
                uint32_t rw[2] = {0, 0};
                if (!okm::safe_read_bytes(tp + 0x00, ft, sizeof(ft)) ||
                    !okm::safe_read_bytes(tp + 0x0C, rw, sizeof(rw))) {
                    valid = false;
                    break;
                }
                if (ft[1] < ft[0] || (ft[1] - ft[0]) % 4 != 0 || (ft[1] - ft[0]) > 1024 * 4) {
                    valid = false;
                    break;
                }
                if (rw[1] < rw[0] || (rw[1] - rw[0]) % 0x24 != 0 || (rw[1] - rw[0]) > 100000 * 0x24) {
                    valid = false;
                    break;
                }
                if (ft[1] > ft[0]) {
                    int32_t f0 = 0;
                    if (!okm::safe_read_i32(static_cast<uintptr_t>(ft[0]), f0) || f0 < 1000 || f0 >= 3000) {
                        valid = false;
                        break;
                    }
                }
            }
            if (!valid) continue;

            g_db_layout.type_stride = stride;
            uint32_t p_ptrs[2] = {0, 0};
            if (okm::safe_read_bytes(db_base + g_db_layout.project_types_off, p_ptrs, sizeof(p_ptrs)) &&
                p_ptrs[0] != 0 && p_ptrs[1] > p_ptrs[0]) {
                uint32_t p_bytes = p_ptrs[1] - p_ptrs[0];
                if (p_bytes % t_cnt == 0) {
                    uint32_t p_stride = p_bytes / t_cnt;
                    if (p_stride >= 0x90 && p_stride <= 0x200) {
                        g_db_layout.project_type_stride = p_stride;
                    }
                }
            }
            g_layout_calibrated = true;
            return true;
        }
    }
    return false;
}

// ============================================================================
// Safe MSVC x86 STL Memory Readers & Writers
// ============================================================================

constexpr size_t kMaxVecBytes = 64 * 1024 * 1024;
constexpr uint32_t kMaxTypes = 4096;
constexpr uint32_t kMaxRows = 100000;
constexpr uint32_t kMaxFields = 1024;
constexpr uint32_t kMaxStrBytes = 4096;

bool read_vec32(uintptr_t vec_addr, uintptr_t& begin_out, uintptr_t& end_out) {
    begin_out = 0;
    end_out = 0;
    if (vec_addr == 0) return false;
    uint32_t ptrs[2] = {0, 0};
    if (!okm::safe_read_bytes(vec_addr, ptrs, sizeof(ptrs))) return false;
    if (ptrs[0] == 0 || ptrs[1] < ptrs[0]) return false;
    if (static_cast<size_t>(ptrs[1] - ptrs[0]) > kMaxVecBytes) return false;
    begin_out = static_cast<uintptr_t>(ptrs[0]);
    end_out = static_cast<uintptr_t>(ptrs[1]);
    return true;
}

uint32_t vec_count(uintptr_t begin, uintptr_t end, uint32_t stride, uint32_t cap_limit) {
    if (begin == 0 || end < begin || stride == 0) return 0;
    size_t diff = static_cast<size_t>(end - begin);
    uint32_t cnt = static_cast<uint32_t>(diff / stride);
    return std::min(cnt, cap_limit);
}

bool read_msvc_string_raw(uintptr_t str_addr, std::string& raw_out, uint32_t* cap_out = nullptr) {
    raw_out.clear();
    if (cap_out) *cap_out = 0;
    if (str_addr == 0) return false;
    uint8_t buf[24]{};
    if (!okm::safe_read_bytes(str_addr, buf, sizeof(buf))) return false;
    uint32_t size = 0;
    uint32_t cap = 0;
    std::memcpy(&size, buf + 16, sizeof(uint32_t));
    std::memcpy(&cap, buf + 20, sizeof(uint32_t));
    if (cap > 1024 * 1024 || size > cap) return false;
    if (cap_out) *cap_out = cap;
    if (size == 0) return true;
    uint32_t to_read = std::min(size, kMaxStrBytes);
    if (cap <= 15) {
        raw_out.assign(reinterpret_cast<const char*>(buf), to_read);
        return true;
    }
    uint32_t ptr = 0;
    std::memcpy(&ptr, buf, sizeof(uint32_t));
    if (ptr < 0x10000) return false;
    raw_out.resize(to_read);
    if (!okm::safe_read_bytes(static_cast<uintptr_t>(ptr), raw_out.data(), to_read)) {
        raw_out.clear();
        return false;
    }
    return true;
}

bool read_msvc_string_utf8(uintptr_t str_addr, std::string& utf8_out, uint32_t* cap_out = nullptr) {
    std::string raw;
    if (!read_msvc_string_raw(str_addr, raw, cap_out)) {
        utf8_out.clear();
        return false;
    }
    utf8_out = wolf_bytes_to_utf8(raw);
    return true;
}

bool write_msvc_string_inplace(uintptr_t str_addr, const std::string& utf8_val, std::string& err_out) {
    if (str_addr == 0) {
        err_out = "Null string address";
        return false;
    }
    uint8_t hdr[24]{};
    if (!okm::safe_read_bytes(str_addr, hdr, sizeof(hdr))) {
        err_out = "Unreadable string struct";
        return false;
    }
    uint32_t cur_size = 0;
    uint32_t cap = 0;
    std::memcpy(&cur_size, hdr + 16, sizeof(uint32_t));
    std::memcpy(&cap, hdr + 20, sizeof(uint32_t));
    if (cap > 1024 * 1024 || cur_size > cap) {
        err_out = "Invalid MSVC string metadata";
        return false;
    }

    // Preserve target string's encoding (CP932 vs UTF-8)
    std::string cur_raw;
    read_msvc_string_raw(str_addr, cur_raw, nullptr);
    bool use_cp932 = !cur_raw.empty() && !is_valid_utf8(cur_raw);
    std::string encoded = use_cp932 ? utf8_to_cp932(utf8_val) : utf8_val;

    if (encoded.size() > cap) {
        err_out = "String exceeds allocated capacity (" + std::to_string(encoded.size()) + " > " + std::to_string(cap) + " bytes)";
        return false;
    }

    uintptr_t data_ptr = str_addr;
    if (cap > 15) {
        uint32_t ptr = 0;
        std::memcpy(&ptr, hdr, sizeof(uint32_t));
        if (ptr < 0x10000) {
            err_out = "Invalid heap string pointer";
            return false;
        }
        data_ptr = static_cast<uintptr_t>(ptr);
    }

    std::string payload = encoded;
    payload.push_back('\0');
    if (!okm::safe_write_bytes(data_ptr, payload.data(), payload.size())) {
        err_out = "Failed to write string bytes";
        return false;
    }
    uint32_t new_size = static_cast<uint32_t>(encoded.size());
    if (!okm::safe_write_bytes(str_addr + 16, &new_size, sizeof(new_size))) {
        err_out = "Failed to update string size";
        return false;
    }
    return true;
}

// ============================================================================
// Live 4-DB Navigation
// ============================================================================

uintptr_t db_base_for_kind(const std::string& kind) {
    if (kind == "user") return g_user_db_addr;
    if (kind == "changeable") return g_cdata_db_addr;
    if (kind == "system") return g_sys_db_addr;
    return 0;
}

uintptr_t resolve_common_vars_ptr() {
    if (g_bound_common_vars_base != 0) {
        return g_bound_common_vars_base;
    }
    if (g_var_mgr_addr != 0) {
        uintptr_t banks_beg = 0, banks_end = 0;
        if (read_vec32(g_var_mgr_addr + g_db_layout.common_vars_off, banks_beg, banks_end) &&
            banks_end - banks_beg >= 12) {
            uintptr_t b0_beg = 0, b0_end = 0;
            if (read_vec32(banks_beg, b0_beg, b0_end) && b0_end > b0_beg) {
                return b0_beg;
            }
        }
    }
    if (g_common_vars_slot == 0) return 0;
    uint32_t deref = 0;
    if (okm::safe_read_u32(g_common_vars_slot, deref) &&
        deref > 0x10000 &&
        okm::is_readable_mem(static_cast<uintptr_t>(deref), 16 * sizeof(int32_t))) {
        return static_cast<uintptr_t>(deref);
    }
    if (okm::is_readable_mem(g_common_vars_slot, 16 * sizeof(int32_t))) {
        return g_common_vars_slot;
    }
    return 0;
}

uint32_t get_var_int_bank_count() {
    if (g_var_mgr_addr == 0) return 0;
    uintptr_t beg = 0, end = 0;
    if (!read_vec32(g_var_mgr_addr + g_db_layout.common_vars_off, beg, end)) return 0;
    return vec_count(beg, end, 12, 64);
}

bool get_var_int_bank_range(uint32_t bank_idx, uintptr_t& beg_out, uint32_t& count_out) {
    beg_out = 0;
    count_out = 0;
    if (g_var_mgr_addr == 0) return false;
    uintptr_t banks_beg = 0, banks_end = 0;
    if (!read_vec32(g_var_mgr_addr + g_db_layout.common_vars_off, banks_beg, banks_end)) return false;
    uint32_t banks = vec_count(banks_beg, banks_end, 12, 64);
    if (bank_idx >= banks) return false;
    uintptr_t b_beg = 0, b_end = 0;
    if (!read_vec32(banks_beg + static_cast<uintptr_t>(bank_idx) * 12, b_beg, b_end)) return false;
    beg_out = b_beg;
    count_out = vec_count(b_beg, b_end, sizeof(int32_t), kMaxRows);
    return true;
}

bool get_var_str_bank_range(uintptr_t& beg_out, uint32_t& count_out) {
    beg_out = 0;
    count_out = 0;
    if (g_var_mgr_addr == 0) return false;
    uintptr_t beg = 0, end = 0;
    if (!read_vec32(g_var_mgr_addr + g_db_layout.string_vars_off, beg, end)) return false;
    beg_out = beg;
    count_out = vec_count(beg, end, 0x18, kMaxRows);
    return count_out > 0;
}

std::string get_var_bank_name(uint32_t type_idx, uint32_t int_banks) {
    if (type_idx == 0) return "通常変数 (V0)";
    if (type_idx < int_banks) return "予備変数" + std::to_string(type_idx) + " (V" + std::to_string(type_idx) + ")";
    return "文字列変数 (S)";
}

std::string get_project_type_name(uintptr_t db_base, uint32_t type_idx) {
    uintptr_t p_beg = 0, p_end = 0;
    if (!read_vec32(db_base + g_db_layout.project_types_off, p_beg, p_end)) return {};
    uint32_t p_cnt = vec_count(p_beg, p_end, g_db_layout.project_type_stride, kMaxTypes);
    if (type_idx >= p_cnt) return {};
    uintptr_t proj = p_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.project_type_stride;
    std::string out;
    read_msvc_string_utf8(proj + g_db_layout.type_name_off, out);
    return out;
}

void read_project_names_vec(uintptr_t vec_addr, std::vector<std::string>& out, uint32_t limit) {
    out.clear();
    uintptr_t beg = 0, end = 0;
    if (!read_vec32(vec_addr, beg, end)) return;
    uint32_t cnt = vec_count(beg, end, 0x18, limit);
    out.reserve(cnt);
    for (uint32_t i = 0; i < cnt; ++i) {
        std::string s;
        read_msvc_string_utf8(beg + static_cast<uintptr_t>(i) * 0x18, s);
        out.push_back(std::move(s));
    }
}

bool resolve_wolf_cell_addr(
    const std::string& kind,
    uint32_t type_idx,
    uint32_t data_idx,
    uint32_t field_idx,
    uintptr_t& addr_out,
    bool& is_string_out
) {
    addr_out = 0;
    is_string_out = false;

    if (kind == "variables") {
        uint32_t int_banks = get_var_int_bank_count();
        uint32_t var_idx = data_idx * 100u + field_idx;
        if (type_idx < int_banks) {
            uintptr_t beg = 0;
            uint32_t cnt = 0;
            if (!get_var_int_bank_range(type_idx, beg, cnt) || var_idx >= cnt) return false;
            addr_out = beg + static_cast<uintptr_t>(var_idx) * sizeof(int32_t);
            is_string_out = false;
            return true;
        }
        if (type_idx == int_banks) {
            uintptr_t beg = 0;
            uint32_t cnt = 0;
            if (!get_var_str_bank_range(beg, cnt) || var_idx >= cnt) return false;
            addr_out = beg + static_cast<uintptr_t>(var_idx) * 0x18;
            is_string_out = true;
            return true;
        }
        return false;
    }

    if (kind == "commonVars") {
        uintptr_t cv = resolve_common_vars_ptr();
        if (cv == 0) return false;
        addr_out = cv + static_cast<uintptr_t>(data_idx) * sizeof(int32_t);
        is_string_out = false;
        return true;
    }

    uintptr_t db_base = db_base_for_kind(kind);
    if (db_base == 0) return false;

    uintptr_t t_beg = 0, t_end = 0;
    if (!read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) return false;
    uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, kMaxTypes);
    if (type_idx >= t_cnt) return false;

    uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.type_stride;

    uintptr_t ft_beg = 0, ft_end = 0;
    if (!read_vec32(type_ptr + 0x00, ft_beg, ft_end)) return false;
    uint32_t f_cnt = vec_count(ft_beg, ft_end, sizeof(int32_t), kMaxFields);
    if (field_idx >= f_cnt) return false;

    int32_t ft = 0;
    if (!okm::safe_read_i32(ft_beg + static_cast<uintptr_t>(field_idx) * sizeof(int32_t), ft)) return false;
    int32_t cat = ft / 1000;
    int32_t sub_idx = ft % 1000;
    if (sub_idx < 0) return false;

    uintptr_t r_beg = 0, r_end = 0;
    if (!read_vec32(type_ptr + 0x0C, r_beg, r_end)) return false;
    uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, kMaxRows);
    if (data_idx >= r_cnt) return false;

    uintptr_t row_ptr = r_beg + static_cast<uintptr_t>(data_idx) * g_db_layout.row_stride;
    if (cat == 1) {
        uintptr_t iv_beg = 0, iv_end = 0;
        if (!read_vec32(row_ptr + 0x00, iv_beg, iv_end)) return false;
        uint32_t iv_cnt = vec_count(iv_beg, iv_end, sizeof(int32_t), kMaxFields);
        if (static_cast<uint32_t>(sub_idx) >= iv_cnt) return false;
        addr_out = iv_beg + static_cast<uintptr_t>(sub_idx) * sizeof(int32_t);
        is_string_out = false;
        return true;
    }
    if (cat == 2) {
        uintptr_t sv_beg = 0, sv_end = 0;
        if (!read_vec32(row_ptr + 0x0C, sv_beg, sv_end)) return false;
        uint32_t sv_cnt = vec_count(sv_beg, sv_end, 0x18, kMaxFields);
        if (static_cast<uint32_t>(sub_idx) >= sv_cnt) return false;
        addr_out = sv_beg + static_cast<uintptr_t>(sub_idx) * 0x18;
        is_string_out = true;
        return true;
    }
    return false;
}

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

std::wstring normalize_lower_w(std::wstring s) {
    for (auto& ch : s) {
        if (ch == L'/') ch = L'\\';
        else ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return s;
}

bool rewrite_save_path_w(LPCWSTR input, std::wstring& out, bool* matched_save_dir_root = nullptr) {
    if (matched_save_dir_root) *matched_save_dir_root = false;
    if (!input || !*input || g_save_redirect_dir_w.empty()) return false;
    // Ultra-fast pre-filter: skip paths that cannot possibly contain "save"
    bool has_save = false;
    for (const wchar_t* p = input; p[0] && p[1] && p[2] && p[3]; ++p) {
        if ((p[0] == L's' || p[0] == L'S') &&
            (p[1] == L'a' || p[1] == L'A') &&
            (p[2] == L'v' || p[2] == L'V') &&
            (p[3] == L'e' || p[3] == L'E')) {
            has_save = true;
            break;
        }
    }
    if (!has_save) return false;
    std::wstring orig(input);
    std::wstring low = normalize_lower_w(orig);

    // Strip Win32 extended-length prefix if present
    if (low.rfind(L"\\\\?\\", 0) == 0) {
        low = low.substr(4);
        orig = orig.substr(4);
    }

    std::wstring tail;
    bool matched = false;
    bool is_root = false;
    if (low == L"save" || low == L".\\save" || low == L"save\\" || low == L".\\save\\") {
        matched = true;
        is_root = true;
    } else if (low.rfind(L"save\\", 0) == 0) {
        matched = true;
        tail = orig.substr(4); // starts with '\' or '/'
    } else if (low.rfind(L".\\save\\", 0) == 0) {
        matched = true;
        tail = orig.substr(6);
    } else if (!g_save_game_dir_lower.empty()) {
        std::wstring prefix = g_save_game_dir_lower + L"\\save";
        if (low == prefix || low == prefix + L"\\") {
            matched = true;
            is_root = true;
        } else if (low.rfind(prefix + L"\\", 0) == 0) {
            matched = true;
            tail = orig.substr(prefix.size());
        }
    }
    if (!matched) return false;

    for (auto& ch : tail) {
        if (ch == L'/') ch = L'\\';
    }
    if (matched_save_dir_root) *matched_save_dir_root = is_root;
    out = g_save_redirect_dir_w + tail;
    return true;
}

bool unrewrite_save_path_w(const std::wstring& input, std::wstring& out) {
    if (input.empty() || g_save_redirect_dir_lower.empty() || g_save_orig_dir_w.empty()) return false;

    std::wstring prefix_orig;
    std::wstring body_orig = input;
    if (body_orig.rfind(L"\\\\?\\UNC\\", 0) == 0 || body_orig.rfind(L"\\\\?\\unc\\", 0) == 0) {
        prefix_orig = body_orig.substr(0, 8);
        body_orig = body_orig.substr(8);
    } else if (body_orig.rfind(L"\\\\?\\", 0) == 0) {
        prefix_orig = body_orig.substr(0, 4);
        body_orig = body_orig.substr(4);
    }

    std::wstring body_low = normalize_lower_w(body_orig);
    if (body_low == g_save_redirect_dir_lower) {
        out = prefix_orig + g_save_orig_dir_w;
        return true;
    }
    if (body_low.rfind(g_save_redirect_dir_lower + L"\\", 0) == 0) {
        out = prefix_orig + g_save_orig_dir_w + body_orig.substr(g_save_redirect_dir_lower.size());
        return true;
    }
    if (!g_save_redirect_vol_rel_lower.empty() && !g_save_orig_vol_rel_w.empty()) {
        if (body_low == g_save_redirect_vol_rel_lower) {
            out = prefix_orig + g_save_orig_vol_rel_w;
            return true;
        }
        if (body_low.rfind(g_save_redirect_vol_rel_lower + L"\\", 0) == 0) {
            out = prefix_orig + g_save_orig_vol_rel_w + body_orig.substr(g_save_redirect_vol_rel_lower.size());
            return true;
        }
    }
    return false;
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
    g_save_redirect_dir_w = utf8_to_wide(redirect_dir_utf8);
    for (auto& ch : g_save_redirect_dir_w) {
        if (ch == L'/') ch = L'\\';
    }
    while (!g_save_redirect_dir_w.empty() && g_save_redirect_dir_w.back() == L'\\') {
        g_save_redirect_dir_w.pop_back();
    }
    g_save_redirect_dir_lower = normalize_lower_w(g_save_redirect_dir_w);

    g_save_game_dir_w = utf8_to_wide(game_dir_utf8);
    for (auto& ch : g_save_game_dir_w) {
        if (ch == L'/') ch = L'\\';
    }
    while (!g_save_game_dir_w.empty() && g_save_game_dir_w.back() == L'\\') {
        g_save_game_dir_w.pop_back();
    }
    g_save_game_dir_lower = normalize_lower_w(g_save_game_dir_w);
    g_save_orig_dir_w = g_save_game_dir_w.empty() ? L"" : (g_save_game_dir_w + L"\\Save");

    g_save_redirect_vol_rel_lower.clear();
    if (g_save_redirect_dir_lower.size() >= 3 && g_save_redirect_dir_lower[1] == L':') {
        g_save_redirect_vol_rel_lower = g_save_redirect_dir_lower.substr(2);
    }
    g_save_orig_vol_rel_w.clear();
    if (g_save_orig_dir_w.size() >= 3 && g_save_orig_dir_w[1] == L':') {
        g_save_orig_vol_rel_w = g_save_orig_dir_w.substr(2);
    }

    std::error_code ec;
    std::filesystem::create_directories(std::filesystem::path(g_save_redirect_dir_w), ec);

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

// ============================================================================
// Locks & Memory Scanner
// ============================================================================

int32_t clamp_lock_val(int32_t cur, const WolfLockRule& r) {
    if (r.mode == "exact") return r.value;
    if (r.mode == "min") return cur < r.value ? r.value : cur;
    if (r.mode == "max") return cur > r.value ? r.value : cur;
    return cur;
}

void apply_locks_once() {
    uintptr_t cv = resolve_common_vars_ptr();
    for (const auto& r : g_locks) {
        if (!r.enabled) continue;
        uintptr_t target = 0;
        if (r.target_kind == "currency") {
            if (cv != 0) target = cv + static_cast<uintptr_t>(g_gold_var_index) * sizeof(int32_t);
        } else if (r.target_kind == "variable") {
            if (cv != 0) target = cv + static_cast<uintptr_t>(r.index) * sizeof(int32_t);
        } else if (r.target_kind == "wolfCell") {
            bool is_str = false;
            if (!r.db_kind.empty()) {
                if (!resolve_wolf_cell_addr(r.db_kind, r.type_index, r.data_index, r.field_index, target, is_str) || is_str) {
                    target = 0;
                }
            } else if (cv != 0) {
                target = cv + static_cast<uintptr_t>(r.index) * sizeof(int32_t);
            }
        } else if (r.target_kind == "memAddr") {
            target = r.mem_addr;
        }
        if (target == 0) continue;
        int32_t cur = 0;
        if (!okm::safe_read_i32(target, cur)) continue;
        int32_t next = clamp_lock_val(cur, r);
        if (next != cur) {
            okm::safe_write_i32(target, next);
        }
    }
}

DWORD WINAPI lock_worker_proc(LPVOID) {
    while (g_running.load()) {
        {
            std::lock_guard<std::mutex> lock(g_state_mutex);
            if (!g_locks.empty()) {
                apply_locks_once();
            }
        }
        Sleep(50);
    }
    return 0;
}

void scan_rw_memory_for_i32(int32_t target, std::vector<MemCandidate>& out) {
    constexpr size_t kMaxCandidates = 250000;
    constexpr size_t kChunkSize = 65536;
    std::vector<MemCandidate> found;
    std::vector<uint8_t> chunk(kChunkSize);
    HANDLE self = GetCurrentProcess();

    const uintptr_t target_addr = reinterpret_cast<uintptr_t>(&target);
    const uintptr_t buf_start = reinterpret_cast<uintptr_t>(chunk.data());
    const uintptr_t buf_end = buf_start + chunk.size();

    uintptr_t addr = 0;
    MEMORY_BASIC_INFORMATION mbi{};
    while (VirtualQuery(reinterpret_cast<LPCVOID>(addr), &mbi, sizeof(mbi)) == sizeof(mbi)) {
        uintptr_t base = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
        size_t region_size = mbi.RegionSize;
        bool valid_type = (mbi.Type == MEM_PRIVATE || mbi.Type == MEM_IMAGE);
        bool rw = (mbi.Protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE)) != 0 &&
                  (mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) == 0;
        bool not_self = (g_self_module == nullptr || mbi.AllocationBase != g_self_module);

        if (mbi.State == MEM_COMMIT && valid_type && rw && not_self &&
            region_size >= 4 && region_size <= 64 * 1024 * 1024) {
            size_t pos = 0;
            while (pos < region_size) {
                size_t to_read = std::min(kChunkSize, region_size - pos);
                SIZE_T bytes_read = 0;
                if (ReadProcessMemory(self, reinterpret_cast<LPCVOID>(base + pos), chunk.data(), to_read, &bytes_read) &&
                    bytes_read >= 4) {
                    size_t limit = static_cast<size_t>(bytes_read) - 4;
                    for (size_t off = 0; off <= limit; off += 4) {
                        int32_t val = 0;
                        std::memcpy(&val, chunk.data() + off, sizeof(int32_t));
                        if (val == target) {
                            uintptr_t hit = base + pos + off;
                            if (hit == target_addr || (hit >= buf_start && hit < buf_end)) {
                                continue;
                            }
                            found.push_back(MemCandidate{hit, val});
                            if (found.size() >= kMaxCandidates) {
                                out.swap(found);
                                return;
                            }
                        }
                    }
                }
                pos += kChunkSize;
            }
        }
        uintptr_t next = base + region_size;
        if (next <= addr) break;
        addr = next;
    }
    out.swap(found);
}

bool json_has_key(const std::string& json, const std::string& key) {
    return json.find("\"" + key + "\"") != std::string::npos;
}

bool extract_json_value_is_string(const std::string& json, const std::string& key) {
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return false;
    auto colon = json.find(':', pos + needle.size());
    if (colon == std::string::npos) return false;
    for (size_t i = colon + 1; i < json.size(); ++i) {
        char c = json[i];
        if (c == ' ' || c == '\t' || c == '\r' || c == '\n') continue;
        return c == '"';
    }
    return false;
}

std::vector<uint32_t> extract_u32_array(const std::string& json, const std::string& key) {
    std::vector<uint32_t> out;
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return out;
    auto lb = json.find('[', pos + needle.size());
    auto rb = lb != std::string::npos ? json.find(']', lb) : std::string::npos;
    if (lb == std::string::npos || rb == std::string::npos) return out;
    std::string inner = json.substr(lb + 1, rb - lb - 1);
    size_t i = 0;
    while (i < inner.size()) {
        while (i < inner.size() && (inner[i] < '0' || inner[i] > '9')) ++i;
        if (i >= inner.size()) break;
        uint32_t val = 0;
        while (i < inner.size() && inner[i] >= '0' && inner[i] <= '9') {
            val = val * 10 + static_cast<uint32_t>(inner[i] - '0');
            ++i;
        }
        out.push_back(val);
    }
    return out;
}

std::string to_lower_str(std::string s) {
    std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return s;
}

void append_tables_for_db(
    const std::string& kind,
    std::ostringstream& oss,
    bool& first
) {
    if (kind == "variables") {
        uint32_t int_banks = get_var_int_bank_count();
        for (uint32_t b = 0; b < int_banks; ++b) {
            uintptr_t beg = 0;
            uint32_t cnt = 0;
            if (!get_var_int_bank_range(b, beg, cnt)) continue;
            uint32_t row_cnt = (cnt + 99u) / 100u;
            if (!first) oss << ",";
            first = false;
            oss << "{\"dbKind\":\"variables\",\"typeIndex\":" << b
                << ",\"name\":\"" << json_escape(get_var_bank_name(b, int_banks))
                << "\",\"rowCount\":" << row_cnt
                << ",\"fieldCount\":" << cnt << "}";
        }
        uintptr_t sbeg = 0;
        uint32_t scnt = 0;
        if (get_var_str_bank_range(sbeg, scnt)) {
            uint32_t row_cnt = (scnt + 99u) / 100u;
            if (!first) oss << ",";
            first = false;
            oss << "{\"dbKind\":\"variables\",\"typeIndex\":" << int_banks
                << ",\"name\":\"" << json_escape(get_var_bank_name(int_banks, int_banks))
                << "\",\"rowCount\":" << row_cnt
                << ",\"fieldCount\":" << scnt << "}";
        }
        return;
    }

    uintptr_t db_base = db_base_for_kind(kind);
    if (db_base == 0) return;

    uintptr_t t_beg = 0, t_end = 0;
    if (!read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) return;
    uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, kMaxTypes);

    for (uint32_t t = 0; t < t_cnt; ++t) {
        uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(t) * g_db_layout.type_stride;
        uintptr_t ft_beg = 0, ft_end = 0;
        read_vec32(type_ptr + 0x00, ft_beg, ft_end);
        uint32_t f_cnt = vec_count(ft_beg, ft_end, sizeof(int32_t), kMaxFields);

        uintptr_t r_beg = 0, r_end = 0;
        read_vec32(type_ptr + 0x0C, r_beg, r_end);
        uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, kMaxRows);

        std::string tname = get_project_type_name(db_base, t);
        if (!first) oss << ",";
        first = false;
        oss << "{\"dbKind\":\"" << json_escape(kind) << "\""
            << ",\"typeIndex\":" << t
            << ",\"name\":\"" << json_escape(tname) << "\""
            << ",\"rowCount\":" << r_cnt
            << ",\"fieldCount\":" << f_cnt << "}";
    }
}

void reply_ok(int64_t req_id, const std::string& json) {
    std::lock_guard<std::mutex> lock(g_rt_mutex);
    if (g_runtime) okm_rt_reply_ok(g_runtime, req_id, json.c_str());
}

void reply_err(int64_t req_id, int32_t code, const std::string& msg) {
    std::lock_guard<std::mutex> lock(g_rt_mutex);
    if (g_runtime) okm_rt_reply_err(g_runtime, req_id, code, msg.c_str(), nullptr);
}

std::string handle_translation_configure_rpc(const std::string& p);
std::string handle_translation_set_entries_rpc(const std::string& p);
std::string handle_translation_poll_captured_rpc(const std::string& p);
std::string handle_translation_extract_runtime_rpc();

void on_rpc_request(int64_t req_id, const char* method, const char* params_json, void*) {
    if (!method) return;
    std::string m(method);
    std::string p = params_json ? params_json : "{}";

    if (m == "session.ping") {
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - g_start_time
        ).count();
        reply_ok(req_id, "{\"uptimeMs\":" + std::to_string(ms) + ",\"inBattle\":false}");
        return;
    }

    std::lock_guard<std::mutex> lock(g_state_mutex);

    if (m == "battle.setFlags") {
        if (p.find("\"godMode\":true") != std::string::npos) g_god_mode = true;
        else if (p.find("\"godMode\":false") != std::string::npos) g_god_mode = false;
        reply_ok(req_id, std::string("{\"godMode\":") + (g_god_mode ? "true" : "false") + ",\"noEncounter\":false}");
        return;
    }

    if (m == "state.overview") {
        uintptr_t cv = resolve_common_vars_ptr();
        int32_t gold = 0;
        if (cv != 0) {
            okm::safe_read_i32(cv + static_cast<uintptr_t>(g_gold_var_index) * sizeof(int32_t), gold);
        }
        size_t active_locks = 0;
        for (const auto& r : g_locks) {
            if (r.enabled) ++active_locks;
        }
        std::ostringstream oss;
        oss << "{\"currency\":" << gold
            << ",\"mapName\":\"" << (g_user_db_addr ? "WOLF 4-DB Live" : (cv ? "WOLF CommonVars" : "WOLF (Live Scan)")) << "\""
            << ",\"inBattle\":false"
            << ",\"godMode\":" << (g_god_mode ? "true" : "false")
            << ",\"noEncounter\":false"
            << ",\"activeLockCount\":" << active_locks << "}";
        reply_ok(req_id, oss.str());
        return;
    }

    if (m == "currency.set") {
        uintptr_t cv = resolve_common_vars_ptr();
        if (cv == 0) {
            reply_err(req_id, -32006, "WOLF CommonVars base is not bound yet; use WOLF Memory Scanner to bind base");
            return;
        }
        int32_t val = static_cast<int32_t>(okm::extract_json_int(p, "value", 0));
        if (!okm::safe_write_i32(cv + static_cast<uintptr_t>(g_gold_var_index) * sizeof(int32_t), val)) {
            reply_err(req_id, -32006, "Failed to write WOLF currency memory");
            return;
        }
        reply_ok(req_id, "{\"currency\":" + std::to_string(val) + "}");
        return;
    }

    if (m == "variables.list") {
        uintptr_t cv = resolve_common_vars_ptr();
        if (cv == 0) {
            reply_ok(req_id, "{\"total\":0,\"entries\":[]}");
            return;
        }
        std::string q = to_lower_str(okm::extract_json_string(p, "query"));
        std::string vf_str = okm::extract_json_string(p, "valueFilter");
        bool has_vf = !vf_str.empty() || (json_has_key(p, "valueFilter") && p.find("\"valueFilter\":null") == std::string::npos);
        int32_t vf_val = !vf_str.empty()
            ? static_cast<int32_t>(std::strtol(vf_str.c_str(), nullptr, 10))
            : static_cast<int32_t>(okm::extract_json_int(p, "valueFilter", 0));
        auto ids = extract_u32_array(p, "ids");

        std::vector<uint32_t> scan_ids;
        if (!ids.empty()) {
            scan_ids = ids;
        } else {
            for (uint32_t i = 0; i < 200; ++i) scan_ids.push_back(i);
        }

        std::ostringstream entries;
        entries << "[";
        size_t count = 0;
        for (uint32_t idx : scan_ids) {
            int32_t val = 0;
            if (!okm::safe_read_i32(cv + static_cast<uintptr_t>(idx) * sizeof(int32_t), val)) continue;
            if (has_vf && val != vf_val) continue;
            std::string name = "CommonVar #" + std::to_string(idx);
            if (!q.empty()) {
                std::string lname = to_lower_str(name);
                std::string lidx = std::to_string(idx);
                std::string lval = std::to_string(val);
                if (lname.find(q) == std::string::npos &&
                    lidx.find(q) == std::string::npos &&
                    lval.find(q) == std::string::npos) {
                    continue;
                }
            }
            if (count > 0) entries << ",";
            entries << "{\"id\":" << idx << ",\"name\":\"" << name << "\",\"value\":" << val << "}";
            ++count;
        }
        entries << "]";
        reply_ok(req_id, "{\"total\":" + std::to_string(count) + ",\"entries\":" + entries.str() + "}");
        return;
    }

    if (m == "variables.set") {
        uintptr_t cv = resolve_common_vars_ptr();
        if (cv == 0) {
            reply_err(req_id, -32006, "WOLF CommonVars base is not bound yet");
            return;
        }
        uint32_t id = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "id", 0)));
        int32_t val = static_cast<int32_t>(okm::extract_json_int(p, "value", 0));
        if (!okm::safe_write_i32(cv + static_cast<uintptr_t>(id) * sizeof(int32_t), val)) {
            reply_err(req_id, -32006, "Failed to write CommonVar");
            return;
        }
        reply_ok(req_id, "{\"ok\":true}");
        return;
    }

    if (m == "wolfDb.listTables") {
        calibrate_db_layout_from_ram();
        std::string req_kind = okm::extract_json_string(p, "dbKind");
        std::ostringstream oss;
        oss << "[";
        bool first = true;
        if (req_kind == "user" || req_kind == "changeable" || req_kind == "system" || req_kind == "variables") {
            append_tables_for_db(req_kind, oss, first);
        } else {
            append_tables_for_db("user", oss, first);
            append_tables_for_db("changeable", oss, first);
            append_tables_for_db("system", oss, first);
            append_tables_for_db("variables", oss, first);
        }
        if (first) {
            uintptr_t cv = resolve_common_vars_ptr();
            if (cv != 0) {
                oss << "{\"dbKind\":\"commonVars\",\"typeIndex\":0,\"name\":\"CommonVars (通常変数)\",\"rowCount\":200,\"fieldCount\":1}";
                first = false;
            }
            if (!g_candidates.empty()) {
                if (!first) oss << ",";
                oss << "{\"dbKind\":\"memScan\",\"typeIndex\":0,\"name\":\"ScannedMemory (实时扫描)\",\"rowCount\":"
                    << g_candidates.size() << ",\"fieldCount\":1}";
            }
        }
        oss << "]";
        reply_ok(req_id, oss.str());
        return;
    }

    if (m == "wolfDb.queryRows") {
        calibrate_db_layout_from_ram();
        std::string kind = okm::extract_json_string(p, "dbKind");
        uint32_t type_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "typeIndex", 0)));
        int offset = std::max(0, okm::extract_json_int(p, "offset", 0));
        bool include_cells = (p.find("\"includeCells\":false") == std::string::npos);
        int max_lim = include_cells ? 500 : 2000;
        int limit = std::max(1, std::min(max_lim, okm::extract_json_int(p, "limit", include_cells ? 200 : 2000)));
        std::string q = to_lower_str(okm::extract_json_string(p, "query"));

        std::ostringstream rows;
        rows << "[";
        int emitted = 0;
        uint32_t total_rows = 0;

        if (kind == "memScan") {
            total_rows = static_cast<uint32_t>(g_candidates.size());
            for (int i = offset; i < static_cast<int>(g_candidates.size()) && emitted < limit; ++i) {
                int32_t cur = g_candidates[i].prev_value;
                okm::safe_read_i32(g_candidates[i].addr, cur);
                if (emitted > 0) rows << ",";
                std::string addr_s = hex_ptr(g_candidates[i].addr);
                rows << "{\"rowIndex\":" << i << ",\"name\":\"" << addr_s
                     << "\",\"cells\":[{\"fieldIndex\":0,\"name\":\"i32\",\"kind\":\"int\",\"value\":" << cur << "}]}";
                ++emitted;
            }
        } else if (kind == "commonVars") {
            uintptr_t cv = resolve_common_vars_ptr();
            if (cv != 0) {
                total_rows = 200;
                for (int i = offset; i < 200 && emitted < limit; ++i) {
                    int32_t cur = 0;
                    if (!okm::safe_read_i32(cv + static_cast<uintptr_t>(i) * sizeof(int32_t), cur)) break;
                    if (emitted > 0) rows << ",";
                    rows << "{\"rowIndex\":" << i << ",\"name\":\"CommonVar #" << i
                         << "\",\"cells\":[{\"fieldIndex\":0,\"name\":\"i32\",\"kind\":\"int\",\"value\":" << cur << "}]}";
                    ++emitted;
                }
            }
        } else if (kind == "variables") {
            uint32_t int_banks = get_var_int_bank_count();
            bool is_str_bank = (type_idx == int_banks);
            uintptr_t beg = 0;
            uint32_t var_cnt = 0;
            bool ok_bank = is_str_bank
                ? get_var_str_bank_range(beg, var_cnt)
                : get_var_int_bank_range(type_idx, beg, var_cnt);
            if (ok_bank) {
                uint32_t group_cnt = (var_cnt + 99u) / 100u;
                total_rows = group_cnt;
                for (uint32_t g = static_cast<uint32_t>(offset); g < group_cnt && emitted < limit; ++g) {
                    uint32_t start_v = g * 100u;
                    uint32_t end_v = std::min(var_cnt, start_v + 100u);
                    std::string gname = std::to_string(start_v) + " ~ " + std::to_string(end_v > 0 ? end_v - 1 : 0);
                    if (!q.empty()) {
                        std::string lg = to_lower_str(gname);
                        std::string lidx = std::to_string(g);
                        if (lg.find(q) == std::string::npos && lidx.find(q) == std::string::npos) continue;
                    }
                    if (emitted > 0) rows << ",";
                    rows << "{\"rowIndex\":" << g << ",\"name\":\"" << json_escape(gname) << "\",\"cells\":[";
                    for (uint32_t f = 0; f < (end_v - start_v); ++f) {
                        uint32_t v_idx = start_v + f;
                        if (f > 0) rows << ",";
                        if (is_str_bank) {
                            std::string sv;
                            uint32_t cap = 0;
                            read_msvc_string_utf8(beg + static_cast<uintptr_t>(v_idx) * 0x18, sv, &cap);
                            rows << "{\"fieldIndex\":" << f
                                 << ",\"name\":\"S[" << v_idx << "]\""
                                 << ",\"kind\":\"string\""
                                 << ",\"value\":\"" << json_escape(sv) << "\""
                                 << ",\"maxBytes\":" << cap << "}";
                        } else {
                            int32_t val = 0;
                            okm::safe_read_i32(beg + static_cast<uintptr_t>(v_idx) * sizeof(int32_t), val);
                            rows << "{\"fieldIndex\":" << f
                                 << ",\"name\":\"V" << type_idx << "[" << v_idx << "]\""
                                 << ",\"kind\":\"int\""
                                 << ",\"value\":" << val << "}";
                        }
                    }
                    rows << "]}";
                    ++emitted;
                }
            }
        } else {
            uintptr_t db_base = db_base_for_kind(kind);
            if (db_base != 0) {
                uintptr_t t_beg = 0, t_end = 0;
                if (read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) {
                    uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, kMaxTypes);
                    if (type_idx < t_cnt) {
                        uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.type_stride;
                        uintptr_t ft_beg = 0, ft_end = 0;
                        read_vec32(type_ptr + 0x00, ft_beg, ft_end);
                        uint32_t f_cnt = vec_count(ft_beg, ft_end, sizeof(int32_t), kMaxFields);
                        std::vector<int32_t> field_types(f_cnt, 0);
                        if (f_cnt > 0) {
                            okm::safe_read_bytes(ft_beg, field_types.data(), f_cnt * sizeof(int32_t));
                        }

                        uintptr_t r_beg = 0, r_end = 0;
                        read_vec32(type_ptr + 0x0C, r_beg, r_end);
                        uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, kMaxRows);
                        total_rows = r_cnt;

                        std::vector<std::string> data_names;
                        std::vector<std::string> field_names;
                        uintptr_t p_beg = 0, p_end = 0;
                        if (read_vec32(db_base + g_db_layout.project_types_off, p_beg, p_end)) {
                            uint32_t p_cnt = vec_count(p_beg, p_end, g_db_layout.project_type_stride, kMaxTypes);
                            if (type_idx < p_cnt) {
                                uintptr_t proj = p_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.project_type_stride;
                                read_project_names_vec(proj + g_db_layout.data_names_off, data_names, r_cnt);
                                read_project_names_vec(proj + g_db_layout.field_names_off, field_names, f_cnt);
                            }
                        }

                        for (uint32_t r = static_cast<uint32_t>(offset); r < r_cnt && emitted < limit; ++r) {
                            uintptr_t row_ptr = r_beg + static_cast<uintptr_t>(r) * g_db_layout.row_stride;
                            uintptr_t iv_beg = 0, iv_end = 0;
                            read_vec32(row_ptr + 0x00, iv_beg, iv_end);
                            uint32_t iv_cnt = vec_count(iv_beg, iv_end, sizeof(int32_t), kMaxFields);
                            std::vector<int32_t> int_vals(iv_cnt, 0);
                            if (iv_cnt > 0) {
                                okm::safe_read_bytes(iv_beg, int_vals.data(), iv_cnt * sizeof(int32_t));
                            }

                            uintptr_t sv_beg = 0, sv_end = 0;
                            read_vec32(row_ptr + 0x0C, sv_beg, sv_end);
                            uint32_t sv_cnt = vec_count(sv_beg, sv_end, 0x18, kMaxFields);

                            std::string dname = (r < data_names.size()) ? data_names[r] : "";
                            if (dname.empty() && sv_cnt > 0) {
                                read_msvc_string_utf8(sv_beg, dname);
                            }
                            if (!q.empty()) {
                                std::string ld = to_lower_str(dname);
                                std::string lidx = std::to_string(r);
                                if (ld.find(q) == std::string::npos && lidx.find(q) == std::string::npos) {
                                    continue;
                                }
                            }

                            if (emitted > 0) rows << ",";
                            rows << "{\"rowIndex\":" << r << ",\"name\":\"" << json_escape(dname) << "\",\"cells\":[";
                            if (include_cells) {
                                for (uint32_t f = 0; f < f_cnt; ++f) {
                                    if (f > 0) rows << ",";
                                    std::string fname = (f < field_names.size() && !field_names[f].empty())
                                        ? field_names[f]
                                        : ("Field #" + std::to_string(f));
                                    int32_t ft = field_types[f];
                                    int32_t cat = ft / 1000;
                                    int32_t sub = ft % 1000;
                                    if (cat == 2 && sub >= 0 && static_cast<uint32_t>(sub) < sv_cnt) {
                                        std::string sv;
                                        uint32_t cap = 0;
                                        read_msvc_string_utf8(sv_beg + static_cast<uintptr_t>(sub) * 0x18, sv, &cap);
                                        rows << "{\"fieldIndex\":" << f
                                             << ",\"name\":\"" << json_escape(fname) << "\""
                                             << ",\"kind\":\"string\""
                                             << ",\"value\":\"" << json_escape(sv) << "\""
                                             << ",\"maxBytes\":" << cap << "}";
                                    } else {
                                        int32_t val = (cat == 1 && sub >= 0 && static_cast<uint32_t>(sub) < iv_cnt)
                                            ? int_vals[static_cast<size_t>(sub)]
                                            : 0;
                                        rows << "{\"fieldIndex\":" << f
                                             << ",\"name\":\"" << json_escape(fname) << "\""
                                             << ",\"kind\":\"int\""
                                             << ",\"value\":" << val << "}";
                                    }
                                }
                            }
                            rows << "]}";
                            ++emitted;
                        }
                    }
                }
            }
        }
        rows << "]";
        reply_ok(req_id, "{\"total\":" + std::to_string(total_rows) + ",\"rows\":" + rows.str() + "}");
        return;
    }

    if (m == "wolfDb.getRow") {
        calibrate_db_layout_from_ram();
        std::string kind = okm::extract_json_string(p, "dbKind");
        uint32_t type_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "typeIndex", 0)));
        uint32_t row_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "rowIndex", 0)));

        if (kind == "variables") {
            uint32_t int_banks = get_var_int_bank_count();
            bool is_str_bank = (type_idx == int_banks);
            uintptr_t beg = 0;
            uint32_t var_cnt = 0;
            bool ok_bank = is_str_bank
                ? get_var_str_bank_range(beg, var_cnt)
                : get_var_int_bank_range(type_idx, beg, var_cnt);
            if (!ok_bank || row_idx * 100u >= var_cnt) {
                reply_err(req_id, -32006, "Variable row out of range");
                return;
            }
            uint32_t start_v = row_idx * 100u;
            uint32_t end_v = std::min(var_cnt, start_v + 100u);
            std::string gname = std::to_string(start_v) + " ~ " + std::to_string(end_v > 0 ? end_v - 1 : 0);
            std::ostringstream row_ss;
            row_ss << "{\"rowIndex\":" << row_idx << ",\"name\":\"" << json_escape(gname) << "\",\"cells\":[";
            for (uint32_t f = 0; f < (end_v - start_v); ++f) {
                uint32_t v_idx = start_v + f;
                if (f > 0) row_ss << ",";
                if (is_str_bank) {
                    std::string sv;
                    uint32_t cap = 0;
                    read_msvc_string_utf8(beg + static_cast<uintptr_t>(v_idx) * 0x18, sv, &cap);
                    row_ss << "{\"fieldIndex\":" << f
                           << ",\"name\":\"S[" << v_idx << "]\""
                           << ",\"kind\":\"string\""
                           << ",\"value\":\"" << json_escape(sv) << "\""
                           << ",\"maxBytes\":" << cap << "}";
                } else {
                    int32_t val = 0;
                    okm::safe_read_i32(beg + static_cast<uintptr_t>(v_idx) * sizeof(int32_t), val);
                    row_ss << "{\"fieldIndex\":" << f
                           << ",\"name\":\"V" << type_idx << "[" << v_idx << "]\""
                           << ",\"kind\":\"int\""
                           << ",\"value\":" << val << "}";
                }
            }
            row_ss << "]}";
            reply_ok(req_id, row_ss.str());
            return;
        }

        uintptr_t db_base = db_base_for_kind(kind);
        uintptr_t t_beg = 0, t_end = 0;
        if (db_base == 0 || !read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) {
            reply_err(req_id, -32006, "WOLF DB not ready");
            return;
        }
        uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, kMaxTypes);
        if (type_idx >= t_cnt) {
            reply_err(req_id, -32006, "Type index out of range");
            return;
        }
        uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.type_stride;
        uintptr_t ft_beg = 0, ft_end = 0;
        read_vec32(type_ptr + 0x00, ft_beg, ft_end);
        uint32_t f_cnt = vec_count(ft_beg, ft_end, sizeof(int32_t), kMaxFields);
        std::vector<int32_t> field_types(f_cnt, 0);
        if (f_cnt > 0) okm::safe_read_bytes(ft_beg, field_types.data(), f_cnt * sizeof(int32_t));

        uintptr_t r_beg = 0, r_end = 0;
        read_vec32(type_ptr + 0x0C, r_beg, r_end);
        uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, kMaxRows);
        if (row_idx >= r_cnt) {
            reply_err(req_id, -32006, "Row index out of range");
            return;
        }

        std::vector<std::string> data_names;
        std::vector<std::string> field_names;
        uintptr_t p_beg = 0, p_end = 0;
        if (read_vec32(db_base + g_db_layout.project_types_off, p_beg, p_end)) {
            uint32_t p_cnt = vec_count(p_beg, p_end, g_db_layout.project_type_stride, kMaxTypes);
            if (type_idx < p_cnt) {
                uintptr_t proj = p_beg + static_cast<uintptr_t>(type_idx) * g_db_layout.project_type_stride;
                read_project_names_vec(proj + g_db_layout.data_names_off, data_names, r_cnt);
                read_project_names_vec(proj + g_db_layout.field_names_off, field_names, f_cnt);
            }
        }

        uintptr_t row_ptr = r_beg + static_cast<uintptr_t>(row_idx) * g_db_layout.row_stride;
        uintptr_t iv_beg = 0, iv_end = 0;
        read_vec32(row_ptr + 0x00, iv_beg, iv_end);
        uint32_t iv_cnt = vec_count(iv_beg, iv_end, sizeof(int32_t), kMaxFields);
        std::vector<int32_t> int_vals(iv_cnt, 0);
        if (iv_cnt > 0) okm::safe_read_bytes(iv_beg, int_vals.data(), iv_cnt * sizeof(int32_t));

        uintptr_t sv_beg = 0, sv_end = 0;
        read_vec32(row_ptr + 0x0C, sv_beg, sv_end);
        uint32_t sv_cnt = vec_count(sv_beg, sv_end, 0x18, kMaxFields);

        std::string dname = (row_idx < data_names.size()) ? data_names[row_idx] : "";
        if (dname.empty() && sv_cnt > 0) read_msvc_string_utf8(sv_beg, dname);

        std::ostringstream row_ss;
        row_ss << "{\"rowIndex\":" << row_idx << ",\"name\":\"" << json_escape(dname) << "\",\"cells\":[";
        for (uint32_t f = 0; f < f_cnt; ++f) {
            if (f > 0) row_ss << ",";
            std::string fname = (f < field_names.size() && !field_names[f].empty())
                ? field_names[f]
                : ("Field #" + std::to_string(f));
            int32_t ft = field_types[f];
            int32_t cat = ft / 1000;
            int32_t sub = ft % 1000;
            if (cat == 2 && sub >= 0 && static_cast<uint32_t>(sub) < sv_cnt) {
                std::string sv;
                uint32_t cap = 0;
                read_msvc_string_utf8(sv_beg + static_cast<uintptr_t>(sub) * 0x18, sv, &cap);
                row_ss << "{\"fieldIndex\":" << f
                       << ",\"name\":\"" << json_escape(fname) << "\""
                       << ",\"kind\":\"string\""
                       << ",\"value\":\"" << json_escape(sv) << "\""
                       << ",\"maxBytes\":" << cap << "}";
            } else {
                int32_t val = (cat == 1 && sub >= 0 && static_cast<uint32_t>(sub) < iv_cnt)
                    ? int_vals[static_cast<size_t>(sub)]
                    : 0;
                row_ss << "{\"fieldIndex\":" << f
                       << ",\"name\":\"" << json_escape(fname) << "\""
                       << ",\"kind\":\"int\""
                       << ",\"value\":" << val << "}";
            }
        }
        row_ss << "]}";
        reply_ok(req_id, row_ss.str());
        return;
    }

    if (m == "wolfDb.setCell") {
        std::string kind = okm::extract_json_string(p, "dbKind");
        uint32_t type_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "typeIndex", 0)));
        uint32_t data_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "dataIndex", 0)));
        uint32_t field_idx = static_cast<uint32_t>(std::max(0, okm::extract_json_int(p, "fieldIndex", 0)));
        bool val_is_str = extract_json_value_is_string(p, "value");

        if (kind == "memScan") {
            int32_t val = static_cast<int32_t>(okm::extract_json_int(p, "value", 0));
            if (data_idx < g_candidates.size() && okm::safe_write_i32(g_candidates[data_idx].addr, val)) {
                g_candidates[data_idx].prev_value = val;
                reply_ok(req_id, "{\"ok\":true}");
                return;
            }
            reply_err(req_id, -32006, "Failed to write scanned memory cell");
            return;
        }

        uintptr_t target = 0;
        bool is_str = false;
        if (!resolve_wolf_cell_addr(kind, type_idx, data_idx, field_idx, target, is_str)) {
            reply_err(req_id, -32006, "WOLF cell address could not be resolved");
            return;
        }

        if (is_str) {
            std::string sval = val_is_str
                ? okm::extract_json_string(p, "value")
                : std::to_string(okm::extract_json_int(p, "value", 0));
            std::string err;
            if (!write_msvc_string_inplace(target, sval, err)) {
                reply_err(req_id, -32006, err);
                return;
            }
            std::string rb;
            read_msvc_string_utf8(target, rb);
            reply_ok(req_id, "{\"ok\":true,\"value\":\"" + json_escape(rb) + "\"}");
            return;
        }

        int32_t ival = val_is_str
            ? static_cast<int32_t>(std::strtol(okm::extract_json_string(p, "value").c_str(), nullptr, 10))
            : static_cast<int32_t>(okm::extract_json_int(p, "value", 0));
        if (!okm::safe_write_i32(target, ival)) {
            reply_err(req_id, -32006, "Failed to write WOLF integer cell");
            return;
        }
        int32_t rb = ival;
        okm::safe_read_i32(target, rb);
        reply_ok(req_id, "{\"ok\":true,\"value\":" + std::to_string(rb) + "}");
        return;
    }

    if (m == "wolfDb.search") {
        std::string req_kind = okm::extract_json_string(p, "dbKind");
        std::string q = to_lower_str(okm::extract_json_string(p, "query"));
        bool has_vf = json_has_key(p, "valueFilter") && p.find("\"valueFilter\":null") == std::string::npos;
        int32_t vf = static_cast<int32_t>(okm::extract_json_int(p, "valueFilter", 0));
        int limit = std::max(1, std::min(300, okm::extract_json_int(p, "limit", 150)));

        std::vector<std::string> kinds;
        if (req_kind == "user" || req_kind == "changeable" || req_kind == "system" || req_kind == "variables") {
            kinds.push_back(req_kind);
        } else {
            kinds = {"user", "changeable", "system", "variables"};
        }

        std::ostringstream hits;
        hits << "[";
        int emitted = 0;
        int total_found = 0;

        for (const auto& kind : kinds) {
            if (kind == "variables") {
                uint32_t int_banks = get_var_int_bank_count();
                for (uint32_t b = 0; b < int_banks; ++b) {
                    uintptr_t beg = 0;
                    uint32_t cnt = 0;
                    if (!get_var_int_bank_range(b, beg, cnt)) continue;
                    std::vector<int32_t> vals(cnt, 0);
                    if (cnt > 0 && !okm::safe_read_bytes(beg, vals.data(), cnt * sizeof(int32_t))) continue;
                    std::string tname = get_var_bank_name(b, int_banks);
                    for (uint32_t i = 0; i < cnt; ++i) {
                        int32_t val = vals[i];
                        if (has_vf && val != vf) continue;
                        std::string fname = "V" + std::to_string(b) + "[" + std::to_string(i) + "]";
                        if (!q.empty()) {
                            std::string lfn = to_lower_str(fname);
                            std::string lval = std::to_string(val);
                            if (lfn.find(q) == std::string::npos && lval.find(q) == std::string::npos) continue;
                        }
                        ++total_found;
                        if (emitted < limit) {
                            uint32_t d_idx = i / 100u;
                            uint32_t f_idx = i % 100u;
                            uint32_t g_start = d_idx * 100u;
                            uint32_t g_end = std::min(cnt, g_start + 100u);
                            std::string dname = std::to_string(g_start) + " ~ " + std::to_string(g_end > 0 ? g_end - 1 : 0);
                            if (emitted > 0) hits << ",";
                            hits << "{\"dbKind\":\"variables\",\"typeIndex\":" << b
                                 << ",\"typeName\":\"" << json_escape(tname) << "\""
                                 << ",\"dataIndex\":" << d_idx
                                 << ",\"dataName\":\"" << json_escape(dname) << "\""
                                 << ",\"fieldIndex\":" << f_idx
                                 << ",\"fieldName\":\"" << json_escape(fname) << "\""
                                 << ",\"kind\":\"int\",\"value\":" << val << "}";
                            ++emitted;
                        }
                    }
                }
                if (!has_vf) {
                    uintptr_t sbeg = 0;
                    uint32_t scnt = 0;
                    if (get_var_str_bank_range(sbeg, scnt)) {
                        std::string tname = get_var_bank_name(int_banks, int_banks);
                        for (uint32_t i = 0; i < scnt; ++i) {
                            std::string sv;
                            read_msvc_string_utf8(sbeg + static_cast<uintptr_t>(i) * 0x18, sv);
                            std::string fname = "S[" + std::to_string(i) + "]";
                            if (!q.empty()) {
                                if (to_lower_str(fname).find(q) == std::string::npos &&
                                    to_lower_str(sv).find(q) == std::string::npos) {
                                    continue;
                                }
                            }
                            ++total_found;
                            if (emitted < limit) {
                                uint32_t d_idx = i / 100u;
                                uint32_t f_idx = i % 100u;
                                uint32_t g_start = d_idx * 100u;
                                uint32_t g_end = std::min(scnt, g_start + 100u);
                                std::string dname = std::to_string(g_start) + " ~ " + std::to_string(g_end > 0 ? g_end - 1 : 0);
                                if (emitted > 0) hits << ",";
                                hits << "{\"dbKind\":\"variables\",\"typeIndex\":" << int_banks
                                     << ",\"typeName\":\"" << json_escape(tname) << "\""
                                     << ",\"dataIndex\":" << d_idx
                                     << ",\"dataName\":\"" << json_escape(dname) << "\""
                                     << ",\"fieldIndex\":" << f_idx
                                     << ",\"fieldName\":\"" << json_escape(fname) << "\""
                                     << ",\"kind\":\"string\",\"value\":\"" << json_escape(sv) << "\"}";
                                ++emitted;
                            }
                        }
                    }
                }
                continue;
            }

            uintptr_t db_base = db_base_for_kind(kind);
            if (db_base == 0) continue;
            uintptr_t t_beg = 0, t_end = 0;
            if (!read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) continue;
            uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, kMaxTypes);

            uintptr_t p_beg = 0, p_end = 0;
            uint32_t p_cnt = 0;
            if (read_vec32(db_base + g_db_layout.project_types_off, p_beg, p_end)) {
                p_cnt = vec_count(p_beg, p_end, g_db_layout.project_type_stride, kMaxTypes);
            }

            for (uint32_t t = 0; t < t_cnt; ++t) {
                uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(t) * g_db_layout.type_stride;
                uintptr_t ft_beg = 0, ft_end = 0;
                read_vec32(type_ptr + 0x00, ft_beg, ft_end);
                uint32_t f_cnt = vec_count(ft_beg, ft_end, sizeof(int32_t), kMaxFields);
                std::vector<int32_t> field_types(f_cnt, 0);
                if (f_cnt > 0) okm::safe_read_bytes(ft_beg, field_types.data(), f_cnt * sizeof(int32_t));

                uintptr_t r_beg = 0, r_end = 0;
                read_vec32(type_ptr + 0x0C, r_beg, r_end);
                uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, kMaxRows);

                std::string tname;
                std::vector<std::string> data_names;
                std::vector<std::string> field_names;
                if (t < p_cnt) {
                    uintptr_t proj = p_beg + static_cast<uintptr_t>(t) * g_db_layout.project_type_stride;
                    read_msvc_string_utf8(proj + g_db_layout.type_name_off, tname);
                    read_project_names_vec(proj + g_db_layout.data_names_off, data_names, r_cnt);
                    read_project_names_vec(proj + g_db_layout.field_names_off, field_names, f_cnt);
                }
                std::string ltname = to_lower_str(tname);

                for (uint32_t r = 0; r < r_cnt; ++r) {
                    uintptr_t row_ptr = r_beg + static_cast<uintptr_t>(r) * g_db_layout.row_stride;
                    uintptr_t iv_beg = 0, iv_end = 0;
                    read_vec32(row_ptr + 0x00, iv_beg, iv_end);
                    uint32_t iv_cnt = vec_count(iv_beg, iv_end, sizeof(int32_t), kMaxFields);
                    std::vector<int32_t> int_vals(iv_cnt, 0);
                    if (iv_cnt > 0) okm::safe_read_bytes(iv_beg, int_vals.data(), iv_cnt * sizeof(int32_t));

                    uintptr_t sv_beg = 0, sv_end = 0;
                    read_vec32(row_ptr + 0x0C, sv_beg, sv_end);
                    uint32_t sv_cnt = vec_count(sv_beg, sv_end, 0x18, kMaxFields);

                    std::string dname = (r < data_names.size()) ? data_names[r] : "";
                    if (dname.empty() && sv_cnt > 0) read_msvc_string_utf8(sv_beg, dname);
                    std::string ldname = to_lower_str(dname);

                    for (uint32_t f = 0; f < f_cnt; ++f) {
                        int32_t ft = field_types[f];
                        int32_t cat = ft / 1000;
                        int32_t sub = ft % 1000;
                        std::string fname = (f < field_names.size() && !field_names[f].empty())
                            ? field_names[f]
                            : ("Field #" + std::to_string(f));
                        if (cat == 1 && sub >= 0 && static_cast<uint32_t>(sub) < iv_cnt) {
                            int32_t val = int_vals[static_cast<size_t>(sub)];
                            if (has_vf && val != vf) continue;
                            if (!q.empty()) {
                                if (ltname.find(q) == std::string::npos &&
                                    ldname.find(q) == std::string::npos &&
                                    to_lower_str(fname).find(q) == std::string::npos &&
                                    std::to_string(val).find(q) == std::string::npos) {
                                    continue;
                                }
                            }
                            ++total_found;
                            if (emitted < limit) {
                                if (emitted > 0) hits << ",";
                                hits << "{\"dbKind\":\"" << json_escape(kind) << "\""
                                     << ",\"typeIndex\":" << t
                                     << ",\"typeName\":\"" << json_escape(tname) << "\""
                                     << ",\"dataIndex\":" << r
                                     << ",\"dataName\":\"" << json_escape(dname) << "\""
                                     << ",\"fieldIndex\":" << f
                                     << ",\"fieldName\":\"" << json_escape(fname) << "\""
                                     << ",\"kind\":\"int\",\"value\":" << val << "}";
                                ++emitted;
                            }
                        } else if (!has_vf && cat == 2 && sub >= 0 && static_cast<uint32_t>(sub) < sv_cnt) {
                            std::string sv;
                            read_msvc_string_utf8(sv_beg + static_cast<uintptr_t>(sub) * 0x18, sv);
                            if (!q.empty()) {
                                if (ltname.find(q) == std::string::npos &&
                                    ldname.find(q) == std::string::npos &&
                                    to_lower_str(fname).find(q) == std::string::npos &&
                                    to_lower_str(sv).find(q) == std::string::npos) {
                                    continue;
                                }
                            }
                            ++total_found;
                            if (emitted < limit) {
                                if (emitted > 0) hits << ",";
                                hits << "{\"dbKind\":\"" << json_escape(kind) << "\""
                                     << ",\"typeIndex\":" << t
                                     << ",\"typeName\":\"" << json_escape(tname) << "\""
                                     << ",\"dataIndex\":" << r
                                     << ",\"dataName\":\"" << json_escape(dname) << "\""
                                     << ",\"fieldIndex\":" << f
                                     << ",\"fieldName\":\"" << json_escape(fname) << "\""
                                     << ",\"kind\":\"string\",\"value\":\"" << json_escape(sv) << "\"}";
                                ++emitted;
                            }
                        }
                    }
                }
            }
        }
        hits << "]";
        reply_ok(req_id, "{\"total\":" + std::to_string(total_found) + ",\"hits\":" + hits.str() + "}");
        return;
    }

    if (m == "wolfMem.status") {
        uintptr_t cv = resolve_common_vars_ptr();
        std::ostringstream oss;
        oss << "{\"peTimestamp\":\"" << hex_u32(g_pe_timestamp) << "\""
            << ",\"matchedSignature\":" << (g_matched_signature.empty() ? "null" : ("\"" + json_escape(g_matched_signature) + "\""))
            << ",\"commonVarsAddr\":" << (cv == 0 ? "null" : ("\"" + hex_ptr(cv) + "\""))
            << ",\"dbManagerAddr\":" << (g_db_manager_addr == 0 ? "null" : ("\"" + hex_ptr(g_db_manager_addr) + "\""))
            << ",\"userDbAddr\":" << (g_user_db_addr == 0 ? "null" : ("\"" + hex_ptr(g_user_db_addr) + "\""))
            << ",\"cDataBaseAddr\":" << (g_cdata_db_addr == 0 ? "null" : ("\"" + hex_ptr(g_cdata_db_addr) + "\""))
            << ",\"sysDbAddr\":" << (g_sys_db_addr == 0 ? "null" : ("\"" + hex_ptr(g_sys_db_addr) + "\""))
            << ",\"varMgrAddr\":" << (g_var_mgr_addr == 0 ? "null" : ("\"" + hex_ptr(g_var_mgr_addr) + "\""))
            << ",\"saveRedirectDir\":" << (g_save_redirect_dir_utf8.empty() ? "null" : ("\"" + json_escape(g_save_redirect_dir_utf8) + "\""))
            << ",\"goldVarIndex\":" << g_gold_var_index
            << ",\"candidateCount\":" << g_candidates.size() << "}";
        reply_ok(req_id, oss.str());
        return;
    }

    if (m == "wolfMem.scan") {
        bool reset = p.find("\"reset\":true") != std::string::npos;
        if (reset) {
            g_candidates.clear();
            reply_ok(req_id, "{\"total\":0,\"entries\":[]}");
            return;
        }
        bool first_scan = p.find("\"firstScan\":true") != std::string::npos;
        int limit = std::max(1, std::min(200, okm::extract_json_int(p, "limit", 100)));
        std::string delta = okm::extract_json_string(p, "delta");
        bool has_val = json_has_key(p, "value") && p.find("\"value\":null") == std::string::npos;
        int32_t target_val = static_cast<int32_t>(okm::extract_json_int(p, "value", 0));

        if (!delta.empty()) {
            std::vector<MemCandidate> next;
            for (const auto& c : g_candidates) {
                int32_t cur = 0;
                if (!okm::safe_read_i32(c.addr, cur)) continue;
                bool keep = false;
                if (delta == "changed") keep = (cur != c.prev_value);
                else if (delta == "increased") keep = (cur > c.prev_value);
                else if (delta == "decreased") keep = (cur < c.prev_value);
                if (keep) next.push_back(MemCandidate{c.addr, cur});
            }
            g_candidates.swap(next);
        } else if (has_val) {
            if (first_scan || g_candidates.empty()) {
                scan_rw_memory_for_i32(target_val, g_candidates);
            } else {
                std::vector<MemCandidate> next;
                for (const auto& c : g_candidates) {
                    int32_t cur = 0;
                    if (okm::safe_read_i32(c.addr, cur) && cur == target_val) {
                        next.push_back(MemCandidate{c.addr, cur});
                    }
                }
                g_candidates.swap(next);
            }
        }

        std::ostringstream entries;
        entries << "[";
        size_t emit = std::min(g_candidates.size(), static_cast<size_t>(limit));
        for (size_t i = 0; i < emit; ++i) {
            int32_t cur = g_candidates[i].prev_value;
            okm::safe_read_i32(g_candidates[i].addr, cur);
            int32_t n0 = cur, n1 = 0, n2 = 0, n3 = 0;
            okm::safe_read_i32(g_candidates[i].addr + 4, n1);
            okm::safe_read_i32(g_candidates[i].addr + 8, n2);
            okm::safe_read_i32(g_candidates[i].addr + 12, n3);
            if (i > 0) entries << ",";
            entries << "{\"address\":\"" << hex_ptr(g_candidates[i].addr)
                    << "\",\"value\":" << cur
                    << ",\"prevValue\":" << g_candidates[i].prev_value
                    << ",\"neighbors\":[" << n0 << "," << n1 << "," << n2 << "," << n3 << "]}";
        }
        entries << "]";
        reply_ok(req_id, "{\"total\":" + std::to_string(g_candidates.size()) + ",\"entries\":" + entries.str() + "}");
        return;
    }

    if (m == "wolfMem.write") {
        std::string addr_s = okm::extract_json_string(p, "address");
        uintptr_t addr = parse_hex_or_dec(addr_s);
        int32_t val = static_cast<int32_t>(okm::extract_json_int(p, "value", 0));
        if (addr == 0 || !okm::safe_write_i32(addr, val)) {
            reply_err(req_id, -32006, "Invalid or non-writable address: " + addr_s);
            return;
        }
        for (auto& c : g_candidates) {
            if (c.addr == addr) c.prev_value = val;
        }
        reply_ok(req_id, "{\"ok\":true}");
        return;
    }

    if (m == "wolfMem.bindBase") {
        std::string addr_s = okm::extract_json_string(p, "address");
        uintptr_t addr = parse_hex_or_dec(addr_s);
        if (addr == 0 || !okm::is_readable_mem(addr, sizeof(int32_t))) {
            reply_err(req_id, -32006, "Invalid or unreadable base address: " + addr_s);
            return;
        }
        g_bound_common_vars_base = addr;
        if (json_has_key(p, "goldVarIndex")) {
            int gvi = okm::extract_json_int(p, "goldVarIndex", 0);
            g_gold_var_index = gvi >= 0 ? static_cast<uint32_t>(gvi) : 0;
        }
        reply_ok(req_id, "{\"commonVarsAddr\":\"" + hex_ptr(g_bound_common_vars_base) + "\",\"goldVarIndex\":" + std::to_string(g_gold_var_index) + "}");
        return;
    }

    if (m == "lock.list") {
        std::ostringstream oss;
        oss << "[";
        for (size_t i = 0; i < g_locks.size(); ++i) {
            const auto& r = g_locks[i];
            if (i > 0) oss << ",";
            oss << "{\"id\":\"" << json_escape(r.id) << "\""
                << ",\"targetKind\":\"" << json_escape(r.target_kind) << "\""
                << ",\"targetPath\":";
            if (r.target_kind == "memAddr") {
                oss << "{\"address\":\"" << hex_ptr(r.mem_addr) << "\"}";
            } else if (r.target_kind == "wolfCell" && !r.db_kind.empty()) {
                oss << "{\"dbKind\":\"" << json_escape(r.db_kind) << "\""
                    << ",\"typeIndex\":" << r.type_index
                    << ",\"dataIndex\":" << r.data_index
                    << ",\"fieldIndex\":" << r.field_index << "}";
            } else {
                oss << "{\"id\":" << r.index << "}";
            }
            oss << ",\"mode\":\"" << json_escape(r.mode) << "\""
                << ",\"value\":" << r.value
                << ",\"enabled\":" << (r.enabled ? "true" : "false") << "}";
        }
        oss << "]";
        reply_ok(req_id, oss.str());
        return;
    }

    if (m == "lock.set") {
        std::string rule_blk = extract_object_block(p, "rule");
        if (rule_blk.empty()) rule_blk = p;
        WolfLockRule rule;
        rule.id = okm::extract_json_string(rule_blk, "id");
        rule.target_kind = okm::extract_json_string(rule_blk, "targetKind");
        rule.mode = okm::extract_json_string(rule_blk, "mode");
        if (rule.mode.empty()) rule.mode = "exact";
        rule.value = static_cast<int32_t>(okm::extract_json_int(rule_blk, "value", 0));
        rule.enabled = rule_blk.find("\"enabled\":false") == std::string::npos;
        std::string path_blk = extract_object_block(rule_blk, "targetPath");
        if (!path_blk.empty()) {
            rule.db_kind = okm::extract_json_string(path_blk, "dbKind");
            rule.type_index = static_cast<uint32_t>(std::max(0, okm::extract_json_int(path_blk, "typeIndex", 0)));
            int d_idx = okm::extract_json_int(path_blk, "dataIndex", -1);
            rule.data_index = d_idx >= 0 ? static_cast<uint32_t>(d_idx) : 0;
            rule.field_index = static_cast<uint32_t>(std::max(0, okm::extract_json_int(path_blk, "fieldIndex", 0)));
            int idx = d_idx >= 0 ? d_idx : okm::extract_json_int(path_blk, "id", 0);
            rule.index = idx >= 0 ? static_cast<uint32_t>(idx) : 0;
            std::string addr_s = okm::extract_json_string(path_blk, "address");
            if (!addr_s.empty()) rule.mem_addr = parse_hex_or_dec(addr_s);
        }
        if (rule.id.empty()) {
            reply_err(req_id, -32602, "missing lock rule id");
            return;
        }
        g_locks.erase(
            std::remove_if(g_locks.begin(), g_locks.end(), [&](const WolfLockRule& x) { return x.id == rule.id; }),
            g_locks.end()
        );
        g_locks.push_back(rule);
        apply_locks_once();
        reply_ok(req_id, "{\"ok\":true}");
        return;
    }

    if (m == "lock.remove") {
        std::string id = okm::extract_json_string(p, "id");
        g_locks.erase(
            std::remove_if(g_locks.begin(), g_locks.end(), [&](const WolfLockRule& x) { return x.id == id; }),
            g_locks.end()
        );
        reply_ok(req_id, "{\"ok\":true}");
        return;
    }

    if (m == "translation.configure") {
        reply_ok(req_id, handle_translation_configure_rpc(p));
        return;
    }

    if (m == "translation.setEntries") {
        reply_ok(req_id, handle_translation_set_entries_rpc(p));
        return;
    }

    if (m == "translation.pollCaptured") {
        reply_ok(req_id, handle_translation_poll_captured_rpc(p));
        return;
    }

    if (m == "translation.extractRuntime") {
        reply_ok(req_id, handle_translation_extract_runtime_rpc());
        return;
    }

    reply_err(req_id, -32601, "Method not supported by WOLF hook: " + m);
}

// ============================================================================
// Translation Subsystem (JSON Map, Filter, DB Patch, DXLib Hook, Font, Title)
// ============================================================================

std::string trim_ascii_ws(const std::string& s) {
    size_t a = 0;
    while (a < s.size() && (s[a] == ' ' || s[a] == '\t' || s[a] == '\r' || s[a] == '\n')) ++a;
    size_t b = s.size();
    while (b > a && (s[b - 1] == ' ' || s[b - 1] == '\t' || s[b - 1] == '\r' || s[b - 1] == '\n')) --b;
    return s.substr(a, b - a);
}

void append_utf8_cp(uint32_t cp, std::string& out) {
    if (cp <= 0x7F) {
        out.push_back(static_cast<char>(cp));
    } else if (cp <= 0x7FF) {
        out.push_back(static_cast<char>(0xC0 | ((cp >> 6) & 0x1F)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp <= 0xFFFF) {
        out.push_back(static_cast<char>(0xE0 | ((cp >> 12) & 0x0F)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    } else if (cp <= 0x10FFFF) {
        out.push_back(static_cast<char>(0xF0 | ((cp >> 18) & 0x07)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
        out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
    }
}

bool parse_json_str_at(const std::string& s, size_t& i, std::string& out) {
    if (i >= s.size() || s[i] != '"') return false;
    ++i;
    out.clear();
    while (i < s.size()) {
        char c = s[i++];
        if (c == '"') return true;
        if (c == '\\' && i < s.size()) {
            char e = s[i++];
            switch (e) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    if (i + 4 <= s.size()) {
                        unsigned int u1 = 0;
                        if (std::sscanf(s.substr(i, 4).c_str(), "%4x", &u1) == 1) {
                            i += 4;
                            if (u1 >= 0xD800 && u1 <= 0xDBFF && i + 6 <= s.size() && s[i] == '\\' && s[i + 1] == 'u') {
                                unsigned int u2 = 0;
                                if (std::sscanf(s.substr(i + 2, 4).c_str(), "%4x", &u2) == 1 && u2 >= 0xDC00 && u2 <= 0xDFFF) {
                                    i += 6;
                                    uint32_t cp = 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00));
                                    append_utf8_cp(cp, out);
                                    break;
                                }
                            }
                            append_utf8_cp(u1, out);
                        }
                    }
                    break;
                }
                default: out.push_back(e); break;
            }
        } else {
            out.push_back(c);
        }
    }
    return false;
}

std::unordered_map<std::string, std::string> parse_json_string_map(const std::string& json, const std::string& key) {
    std::unordered_map<std::string, std::string> res;
    std::string pat = "\"" + key + "\"";
    size_t pos = json.find(pat);
    if (pos == std::string::npos) return res;
    pos += pat.size();
    while (pos < json.size() && (json[pos] == ' ' || json[pos] == '\t' || json[pos] == '\r' || json[pos] == '\n' || json[pos] == ':')) ++pos;
    if (pos >= json.size() || json[pos] != '{') return res;
    ++pos;
    while (pos < json.size()) {
        while (pos < json.size() && (json[pos] == ' ' || json[pos] == '\t' || json[pos] == '\r' || json[pos] == '\n' || json[pos] == ',')) ++pos;
        if (pos >= json.size() || json[pos] == '}') break;
        std::string k, v;
        if (!parse_json_str_at(json, pos, k)) break;
        while (pos < json.size() && (json[pos] == ' ' || json[pos] == '\t' || json[pos] == '\r' || json[pos] == '\n' || json[pos] == ':')) ++pos;
        if (pos < json.size() && json[pos] == '"') {
            if (!parse_json_str_at(json, pos, v)) break;
            if (!k.empty() && !v.empty()) {
                res[std::move(k)] = std::move(v);
            }
        } else {
            // skip non-string value
            while (pos < json.size() && json[pos] != ',' && json[pos] != '}') ++pos;
        }
    }
    return res;
}

bool wolf_is_single_junk_w(const std::wstring& w) {
    if (w.size() != 1) return false;
    wchar_t c = w[0];
    if (c < 0x30 || (c >= 0x3A && c <= 0x40) || (c >= 0x5B && c <= 0x60) || (c >= 0x7B && c <= 0x7F)) return true;
    if ((c >= 0x2000 && c <= 0x206F) || (c >= 0x2500 && c <= 0x25FF)) return true;
    if ((c >= 0x3000 && c <= 0x30FF) || (c >= 0x31F0 && c <= 0x31FF)) return true;
    if ((c >= 0xFF00 && c <= 0xFF20) || (c >= 0xFF3B && c <= 0xFF40) || (c >= 0xFF5B && c <= 0xFF9F)) return true;
    return false;
}

std::string strip_wolf_control_codes_u8(const std::string& s) {
    std::string out;
    out.reserve(s.size());
    size_t i = 0;
    const size_t n = s.size();
    // Skip leading WOLF face/header prefix "@123\n" or "@123\r\n"
    if (n >= 2 && s[0] == '@' && std::isdigit(static_cast<unsigned char>(s[1]))) {
        size_t p = 1;
        while (p < n && std::isdigit(static_cast<unsigned char>(s[p]))) ++p;
        if (p < n && s[p] == '\r') ++p;
        if (p < n && s[p] == '\n') {
            i = p + 1;
        } else if (p == n) {
            return {};
        }
    }
    while (i < n) {
        unsigned char ch = static_cast<unsigned char>(s[i]);
        if (ch == '\\' && i + 1 < n) {
            char next = s[i + 1];
            bool is_simple = (next == 'E' || next == 'N' || next == '@' || next == '<' || next == '>' ||
                              next == '-' || next == '+' || next == '!' || next == '.' || next == '^' ||
                              next == '\\' || next == 'n' || next == 'r');
            if (is_simple && !(next == 'r' && i + 2 < n && s[i + 2] == '[')) {
                i += 2;
                continue;
            }
            if (std::isalpha(static_cast<unsigned char>(next))) {
                size_t tag_end = i + 2;
                while (tag_end < n && std::isalpha(static_cast<unsigned char>(s[tag_end]))) ++tag_end;
                if (tag_end < n && s[tag_end] == '[') {
                    size_t close = s.find(']', tag_end + 1);
                    if (close != std::string::npos) {
                        std::string tag = s.substr(i + 1, tag_end - (i + 1));
                        if (tag == "r") {
                            std::string inner = s.substr(tag_end + 1, close - (tag_end + 1));
                            size_t comma = inner.find(',');
                            out += (comma != std::string::npos) ? inner.substr(0, comma) : inner;
                        }
                        i = close + 1;
                        continue;
                    }
                }
            }
        } else if (ch == '<' && i + 2 < n && s[i + 2] == '>' &&
                   (s[i + 1] == 'L' || s[i + 1] == 'R' || s[i + 1] == 'C')) {
            i += 3;
            continue;
        }
        out.push_back(s[i]);
        ++i;
    }
    return out;
}

bool wolf_is_translatable_candidate(const std::string& raw) {
    std::string tr = trim_ascii_ws(raw);
    if (tr.size() <= 1) return false;
    // Reject binary control bytes (except CR/LF/TAB)
    for (unsigned char c : tr) {
        if (c < 0x20 && c != '\r' && c != '\n' && c != '\t') return false;
    }
    if (tr.rfind("//", 0) == 0 || tr.rfind("http://", 0) == 0 || tr.rfind("https://", 0) == 0) {
        return false;
    }

    std::string low = to_lower_str(tr);
    static constexpr const char* kExts[] = {
        ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ogg", ".wav", ".mp3", ".mid", ".midi",
        ".ttf", ".otf", ".dat", ".mps", ".wolf", ".txt", ".ini", ".exe", ".dll", ".csv", ".sav", ".log"
    };
    for (const char* ext : kExts) {
        size_t el = std::strlen(ext);
        if (low.size() >= el && low.compare(low.size() - el, el, ext) == 0) return false;
    }
    static constexpr const char* kDirs[] = {
        "charachip/", "mapchip/", "picture/", "bgm/", "se/", "basicdata/", "data/", "mapdata/",
        "systemfile/", "graphic/", "save/", "battleeffect/", "cutin/", "enemygraphic/", "ficon/",
        "fog_background/", "cg/", "hscene/", "hword/"
    };
    for (const char* dir : kDirs) {
        if (low.rfind(dir, 0) == 0 || low.find(std::string("\\") + dir) != std::string::npos) return false;
    }

    std::string plain = trim_ascii_ws(strip_wolf_control_codes_u8(tr));
    if (plain.size() <= 1) return false;
    std::wstring pw = utf8_to_wide(plain);
    if (pw.size() <= 1 || wolf_is_single_junk_w(pw)) return false;

    bool has_cjk_or_kana = false;
    bool has_alpha = false;
    bool has_space = false;
    bool has_underscore_or_slash = false;
    for (wchar_t wc : pw) {
        if ((wc >= 0x3040 && wc <= 0x30FF) || (wc >= 0x3400 && wc <= 0x9FFF) ||
            (wc >= 0xFF65 && wc <= 0xFF9F) || (wc >= 0xAC00 && wc <= 0xD7AF)) {
            has_cjk_or_kana = true;
            break;
        }
        if ((wc >= L'A' && wc <= L'Z') || (wc >= L'a' && wc <= L'z')) has_alpha = true;
        if (wc == L' ') has_space = true;
        if (wc == L'_' || wc == L'/' || wc == L'\\') has_underscore_or_slash = true;
    }
    if (has_cjk_or_kana) return true;
    if (!has_alpha) return false;
    if (has_underscore_or_slash && !has_space) return false;
    // Reject short ASCII-only codes/identifiers like "EV01", "HP", "OK", "MP"
    if (pw.size() < 4 && !has_space) return false;
    return true;
}

bool is_transient_wolf_title(const std::string& u8) {
    if (u8.find("Starting up, initializing") != std::string::npos) return true;
    if (u8.find("Taking Screenshot") != std::string::npos) return true;
    if (u8.find("\xE8\xB5\xB7\xE5\x8B\x95\xE4\xB8\xAD\xE3\x81\xA7\xE3\x81\x99") != std::string::npos) return true;
    return false;
}

void wolf_queue_capture(const std::string& raw, const std::string& ctx) {
    if (!g_trans_enabled.load() || !g_trans_capture.load()) return;
    if (!wolf_is_translatable_candidate(raw)) return;
    std::wstring w = utf8_to_wide(raw);
    std::lock_guard<std::mutex> lk(g_trans_mu);
    if (g_trans_outputs_w.count(w) > 0 || g_trans_dict.count(raw) > 0) return;
    if (g_trans_captured.size() >= g_trans_max_captured || g_trans_captured_set.count(raw) > 0) return;
    g_trans_captured_set.insert(raw);
    g_trans_captured.emplace_back(raw, ctx);
}

bool exe_imports_heap_create() {
    HMODULE mod = GetModuleHandleW(nullptr);
    if (!mod) return true;
    auto base = reinterpret_cast<const uint8_t*>(mod);
    auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return true;
    auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return true;
    const auto& dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (dir.VirtualAddress == 0 || dir.Size == 0) return false;
    auto* imp = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress);
    for (; imp->Name != 0; ++imp) {
        const char* dll_name = reinterpret_cast<const char*>(base + imp->Name);
        if (!dll_name || _stricmp(dll_name, "KERNEL32.dll") != 0) continue;
        uintptr_t thunk_rva = imp->OriginalFirstThunk ? imp->OriginalFirstThunk : imp->FirstThunk;
        if (!thunk_rva) continue;
        auto* thunk = reinterpret_cast<const IMAGE_THUNK_DATA*>(base + thunk_rva);
        for (; thunk->u1.AddressOfData != 0; ++thunk) {
            if (IMAGE_SNAP_BY_ORDINAL(thunk->u1.Ordinal)) continue;
            auto* ibn = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(base + thunk->u1.AddressOfData);
            if (std::strcmp(reinterpret_cast<const char*>(ibn->Name), "HeapCreate") == 0) {
                return true;
            }
        }
    }
    return false;
}

bool write_msvc_string_trans(uintptr_t str_addr, const std::string& utf8_val, bool use_cp932) {
    if (str_addr == 0) return false;
    uint8_t hdr[24]{};
    if (!okm::safe_read_bytes(str_addr, hdr, sizeof(hdr))) return false;
    uint32_t cur_size = 0, cap = 0;
    std::memcpy(&cur_size, hdr + 16, sizeof(uint32_t));
    std::memcpy(&cap, hdr + 20, sizeof(uint32_t));
    if (cap > 1024 * 1024 || cur_size > cap) return false;

    std::string encoded = use_cp932 ? utf8_to_cp932(utf8_val) : utf8_val;
    if (encoded.empty() && !utf8_val.empty()) return false;

    if (encoded.size() <= cap) {
        uintptr_t data_ptr = str_addr;
        if (cap > 15) {
            uint32_t ptr = 0;
            std::memcpy(&ptr, hdr, sizeof(uint32_t));
            if (ptr < 0x10000) return false;
            data_ptr = static_cast<uintptr_t>(ptr);
        }
        std::string payload = encoded;
        payload.push_back('\0');
        if (!okm::safe_write_bytes(data_ptr, payload.data(), payload.size())) return false;
        uint32_t new_size = static_cast<uint32_t>(encoded.size());
        return okm::safe_write_bytes(str_addr + 16, &new_size, sizeof(new_size));
    }

    if (use_cp932 || !g_exe_uses_process_heap) return false;
    uint32_t new_cap = ((static_cast<uint32_t>(encoded.size()) + 16u) & ~15u) - 1u;
    HANDLE heap = GetProcessHeap();
    if (!heap) return false;
    char* mem = static_cast<char*>(HeapAlloc(heap, 0, static_cast<SIZE_T>(new_cap) + 1));
    if (!mem) return false;
    std::memcpy(mem, encoded.data(), encoded.size());
    mem[encoded.size()] = '\0';

    uint8_t new_hdr[24]{};
    uint32_t ptr32 = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(mem));
    uint32_t new_size = static_cast<uint32_t>(encoded.size());
    std::memcpy(new_hdr + 0, &ptr32, sizeof(ptr32));
    std::memcpy(new_hdr + 16, &new_size, sizeof(new_size));
    std::memcpy(new_hdr + 20, &new_cap, sizeof(new_cap));
    return okm::safe_write_bytes(str_addr, new_hdr, sizeof(new_hdr));
}

template <typename Fn>
void for_each_wolf_db_string(Fn&& cb) {
    const char* kinds[3] = { "system", "user", "changeable" };
    for (const char* kind : kinds) {
        uintptr_t db_base = db_base_for_kind(kind);
        if (db_base == 0) continue;
        uintptr_t t_beg = 0, t_end = 0;
        if (!read_vec32(db_base + g_db_layout.types_off, t_beg, t_end)) continue;
        uint32_t t_cnt = vec_count(t_beg, t_end, g_db_layout.type_stride, 256);
        for (uint32_t ti = 0; ti < t_cnt; ++ti) {
            uintptr_t type_ptr = t_beg + static_cast<uintptr_t>(ti) * g_db_layout.type_stride;
            uintptr_t f_beg = 0, f_end = 0;
            read_vec32(type_ptr + 0x00, f_beg, f_end);
            uint32_t f_cnt = vec_count(f_beg, f_end, sizeof(int32_t), 256);
            std::vector<int32_t> ftypes(f_cnt, 0);
            if (f_cnt > 0) okm::safe_read_bytes(f_beg, ftypes.data(), f_cnt * sizeof(int32_t));
            uintptr_t r_beg = 0, r_end = 0;
            read_vec32(type_ptr + 0x0C, r_beg, r_end);
            uint32_t r_cnt = vec_count(r_beg, r_end, g_db_layout.row_stride, 5000);
            for (uint32_t r = 0; r < r_cnt; ++r) {
                uintptr_t row_ptr = r_beg + static_cast<uintptr_t>(r) * g_db_layout.row_stride;
                uintptr_t sv_beg = 0, sv_end = 0;
                read_vec32(row_ptr + 0x0C, sv_beg, sv_end);
                uint32_t sv_cnt = vec_count(sv_beg, sv_end, 0x18, 256);
                std::unordered_set<uint32_t> visited_sub;
                for (uint32_t f = 0; f < f_cnt; ++f) {
                    int32_t ft = ftypes[f];
                    if (ft / 1000 == 2) {
                        int32_t sub = ft % 1000;
                        if (sub >= 0 && static_cast<uint32_t>(sub) < sv_cnt && visited_sub.insert(static_cast<uint32_t>(sub)).second) {
                            cb(sv_beg + static_cast<uintptr_t>(sub) * 0x18, std::string("wolf.db.") + kind);
                        }
                    }
                }
                for (uint32_t s = 0; s < sv_cnt; ++s) {
                    if (visited_sub.count(s) == 0) {
                        cb(sv_beg + static_cast<uintptr_t>(s) * 0x18, std::string("wolf.db.") + kind);
                    }
                }
            }
        }
    }
    uintptr_t s_beg = 0;
    uint32_t s_cnt = 0;
    if (get_var_str_bank_range(s_beg, s_cnt)) {
        uint32_t cnt = (std::min)(s_cnt, 4096u);
        for (uint32_t i = 0; i < cnt; ++i) {
            cb(s_beg + static_cast<uintptr_t>(i) * 0x18, "wolf.var");
        }
    }
}

void apply_wolf_ram_translations();
bool wolf_write_std_string(uintptr_t str_addr, const std::string& encoded);
std::string wolf_encode_runtime_str(const std::string& utf8, bool hint_cp932);

void apply_wolf_db_translations() {
    if (!g_trans_enabled.load()) return;
    std::unordered_map<std::string, std::string> dict_copy;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        dict_copy = g_trans_dict;
    }
    if (dict_copy.empty()) return;
    for_each_wolf_db_string([&](uintptr_t addr, const std::string&) {
        auto it_saved = g_db_saved_strings.find(addr);
        if (it_saved == g_db_saved_strings.end()) {
            uint8_t hdr[24]{};
            if (!okm::safe_read_bytes(addr, hdr, sizeof(hdr))) return;
            std::string raw;
            if (!read_msvc_string_raw(addr, raw, nullptr) || raw.empty()) return;
            bool cp932 = !is_valid_utf8(raw);
            std::string orig_u8 = wolf_bytes_to_utf8(raw);
            if (orig_u8.empty()) return;
            SavedMsvcString saved;
            std::memcpy(saved.orig_hdr, hdr, sizeof(hdr));
            saved.orig_raw = std::move(raw);
            saved.orig_utf8 = orig_u8;
            saved.use_cp932 = cp932;
            saved.used_assign = false;
            it_saved = g_db_saved_strings.emplace(addr, std::move(saved)).first;
        }
        auto dit = dict_copy.find(it_saved->second.orig_utf8);
        if (dit != dict_copy.end() && !dit->second.empty()) {
            std::string cur_u8;
            if (read_msvc_string_utf8(addr, cur_u8) && cur_u8 != dit->second) {
                if (g_wolf_str_assign_cstr != 0) {
                    std::string encoded = wolf_encode_runtime_str(dit->second, it_saved->second.use_cp932);
                    if (!encoded.empty() && wolf_write_std_string(addr, encoded)) {
                        it_saved->second.used_assign = true;
                    }
                } else {
                    write_msvc_string_trans(addr, dit->second, it_saved->second.use_cp932);
                }
            }
        }
    });
    apply_wolf_ram_translations();
}

void restore_wolf_db_translations() {
    for (const auto& kv : g_db_saved_strings) {
        if (kv.second.used_assign && g_wolf_str_assign_cstr != 0) {
            wolf_write_std_string(kv.first, kv.second.orig_raw);
        } else {
            okm::safe_write_bytes(kv.first, kv.second.orig_hdr, sizeof(kv.second.orig_hdr));
        }
    }
}

HWND find_wolf_main_hwnd() {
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
}

void sync_wolf_window_title() {
    HWND hwnd = find_wolf_main_hwnd();
    if (!hwnd) return;
    std::wstring target;
    {
        std::lock_guard<std::mutex> tlk(g_title_mu);
        g_main_hwnd = hwnd;
        if (g_orig_title_w.empty()) {
            int len = GetWindowTextLengthW(hwnd);
            if (len > 0) {
                std::wstring buf(static_cast<size_t>(len) + 1, L'\0');
                int got = GetWindowTextW(hwnd, buf.data(), len + 1);
                if (got > 0) {
                    buf.resize(static_cast<size_t>(got));
                    std::string u8 = wide_to_utf8(buf);
                    if (!is_transient_wolf_title(u8)) {
                        g_orig_title_w = buf;
                        g_orig_title_utf8 = u8;
                    }
                }
            }
        }
        if (g_orig_title_w.empty()) return;
        target = g_orig_title_w;
        if (g_trans_enabled.load()) {
            std::lock_guard<std::mutex> dlk(g_trans_mu);
            auto it = g_trans_dict_w.find(g_orig_title_w);
            if (it != g_trans_dict_w.end() && !it->second.empty()) {
                target = it->second;
            }
        }
    }
    if (g_trans_enabled.load() && !g_orig_title_utf8.empty() && !is_transient_wolf_title(g_orig_title_utf8)) {
        wolf_queue_capture(g_orig_title_utf8, "wolf.title");
    }
    std::lock_guard<std::mutex> tlk(g_title_mu);
    if (!target.empty() && target != g_last_applied_title_w) {
        {
            TlsGuard guard(g_tls_in_title);
            DefWindowProcW(hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(target.c_str()));
            SetWindowPos(hwnd, nullptr, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        g_last_applied_title_w = target;
    }
}

BOOL WINAPI hook_SetWindowTextW(HWND hwnd, LPCWSTR lpString) {
    if (!g_orig_SetWindowTextW) return FALSE;
    if (!tls_flag_is_set(g_tls_in_title) && hwnd && hwnd == g_main_hwnd && lpString && *lpString) {
        std::wstring incoming(lpString);
        std::string incoming_u8 = wide_to_utf8(incoming);
        bool transient = is_transient_wolf_title(incoming_u8);
        bool is_output = false;
        {
            std::lock_guard<std::mutex> dlk(g_trans_mu);
            is_output = g_trans_outputs_w.count(incoming) > 0;
        }
        if (!is_output && !transient) {
            std::lock_guard<std::mutex> tlk(g_title_mu);
            g_orig_title_w = incoming;
            g_orig_title_utf8 = incoming_u8;
        }
        if (g_trans_enabled.load() && !transient) {
            std::wstring tr;
            {
                std::lock_guard<std::mutex> dlk(g_trans_mu);
                auto it = g_trans_dict_w.find(incoming);
                if (it != g_trans_dict_w.end() && !it->second.empty()) tr = it->second;
            }
            if (!tr.empty()) {
                BOOL ok = FALSE;
                {
                    TlsGuard guard(g_tls_in_title);
                    ok = g_orig_SetWindowTextW(hwnd, tr.c_str());
                }
                std::lock_guard<std::mutex> tlk(g_title_mu);
                g_last_applied_title_w = tr;
                return ok;
            }
            wolf_queue_capture(incoming_u8, "wolf.title");
        }
    }
    return g_orig_SetWindowTextW(hwnd, lpString);
}

BOOL WINAPI hook_SetWindowTextA(HWND hwnd, LPCSTR lpString) {
    if (!g_orig_SetWindowTextA) return FALSE;
    if (!tls_flag_is_set(g_tls_in_title) && hwnd && hwnd == g_main_hwnd && lpString && *lpString) {
        std::wstring incoming = acp_to_wide(lpString);
        if (!incoming.empty()) {
            std::string incoming_u8 = wide_to_utf8(incoming);
            bool transient = is_transient_wolf_title(incoming_u8);
            bool is_output = false;
            {
                std::lock_guard<std::mutex> dlk(g_trans_mu);
                is_output = g_trans_outputs_w.count(incoming) > 0;
            }
            if (!is_output && !transient) {
                std::lock_guard<std::mutex> tlk(g_title_mu);
                g_orig_title_w = incoming;
                g_orig_title_utf8 = incoming_u8;
            }
            if (g_trans_enabled.load() && !transient) {
                std::wstring tr;
                {
                    std::lock_guard<std::mutex> dlk(g_trans_mu);
                    auto it = g_trans_dict_w.find(incoming);
                    if (it != g_trans_dict_w.end() && !it->second.empty()) tr = it->second;
                }
                if (!tr.empty()) {
                    {
                        TlsGuard guard(g_tls_in_title);
                        DefWindowProcW(hwnd, WM_SETTEXT, 0, reinterpret_cast<LPARAM>(tr.c_str()));
                    }
                    std::lock_guard<std::mutex> tlk(g_title_mu);
                    g_last_applied_title_w = tr;
                    return TRUE;
                }
                wolf_queue_capture(incoming_u8, "wolf.title");
            }
        }
    }
    return g_orig_SetWindowTextA(hwnd, lpString);
}

bool wolf_is_symbol_font_w(const wchar_t* face) {
    if (!face || !*face) return false;
    std::wstring low;
    for (const wchar_t* p = face; *p; ++p) {
        wchar_t c = *p;
        low.push_back((c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c + (L'a' - L'A')) : c);
    }
    static constexpr const wchar_t* kSkip[] = { L"symbol", L"wingding", L"webding", L"marlett", L"fontawesome" };
    for (const wchar_t* s : kSkip) if (low.find(s) != std::wstring::npos) return true;
    return false;
}

bool wolf_is_symbol_font_a(const char* face) {
    if (!face || !*face) return false;
    std::string low = to_lower_str(face);
    static constexpr const char* kSkip[] = { "symbol", "wingding", "webding", "marlett", "fontawesome" };
    for (const char* s : kSkip) if (low.find(s) != std::string::npos) return true;
    return false;
}

HFONT WINAPI hook_wolf_CreateFontW(int cHeight, int cWidth, int cEsc, int cOri, int cWeight, DWORD bItalic, DWORD bUnder, DWORD bStrike, DWORD iCharSet, DWORD iOutPrec, DWORD iClipPrec, DWORD iQual, DWORD iPitch, LPCWSTR pszFace) {
    if (!g_orig_CreateFontW) return nullptr;
    if (g_trans_enabled.load() && iCharSet != SYMBOL_CHARSET && !wolf_is_symbol_font_w(pszFace)) {
        return g_orig_CreateFontW(cHeight, cWidth, cEsc, cOri, cWeight, bItalic, bUnder, bStrike, GB2312_CHARSET, iOutPrec, iClipPrec, iQual, iPitch, L"Microsoft YaHei");
    }
    return g_orig_CreateFontW(cHeight, cWidth, cEsc, cOri, cWeight, bItalic, bUnder, bStrike, iCharSet, iOutPrec, iClipPrec, iQual, iPitch, pszFace);
}

HFONT WINAPI hook_wolf_CreateFontA(int cHeight, int cWidth, int cEsc, int cOri, int cWeight, DWORD bItalic, DWORD bUnder, DWORD bStrike, DWORD iCharSet, DWORD iOutPrec, DWORD iClipPrec, DWORD iQual, DWORD iPitch, LPCSTR pszFace) {
    if (!g_orig_CreateFontA) return nullptr;
    if (g_trans_enabled.load() && iCharSet != SYMBOL_CHARSET && !wolf_is_symbol_font_a(pszFace)) {
        if (g_orig_CreateFontW) {
            return g_orig_CreateFontW(cHeight, cWidth, cEsc, cOri, cWeight, bItalic, bUnder, bStrike, GB2312_CHARSET, iOutPrec, iClipPrec, iQual, iPitch, L"Microsoft YaHei");
        }
        return g_orig_CreateFontA(cHeight, cWidth, cEsc, cOri, cWeight, bItalic, bUnder, bStrike, GB2312_CHARSET, iOutPrec, iClipPrec, iQual, iPitch, "Microsoft YaHei");
    }
    return g_orig_CreateFontA(cHeight, cWidth, cEsc, cOri, cWeight, bItalic, bUnder, bStrike, iCharSet, iOutPrec, iClipPrec, iQual, iPitch, pszFace);
}

HFONT WINAPI hook_wolf_CreateFontIndirectW(const LOGFONTW* lplf) {
    if (!g_orig_CreateFontIndirectW) return nullptr;
    if (g_trans_enabled.load() && lplf && lplf->lfCharSet != SYMBOL_CHARSET && !wolf_is_symbol_font_w(lplf->lfFaceName)) {
        LOGFONTW copy = *lplf;
        wcsncpy_s(copy.lfFaceName, LF_FACESIZE, L"Microsoft YaHei", _TRUNCATE);
        copy.lfCharSet = GB2312_CHARSET;
        return g_orig_CreateFontIndirectW(&copy);
    }
    return g_orig_CreateFontIndirectW(lplf);
}

HFONT WINAPI hook_wolf_CreateFontIndirectA(const LOGFONTA* lplf) {
    if (!g_orig_CreateFontIndirectA_wf) return nullptr;
    if (g_trans_enabled.load() && lplf && lplf->lfCharSet != SYMBOL_CHARSET && !wolf_is_symbol_font_a(lplf->lfFaceName)) {
        if (g_orig_CreateFontIndirectW) {
            LOGFONTW w{};
            w.lfHeight = lplf->lfHeight; w.lfWidth = lplf->lfWidth;
            w.lfEscapement = lplf->lfEscapement; w.lfOrientation = lplf->lfOrientation;
            w.lfWeight = lplf->lfWeight; w.lfItalic = lplf->lfItalic;
            w.lfUnderline = lplf->lfUnderline; w.lfStrikeOut = lplf->lfStrikeOut;
            w.lfCharSet = GB2312_CHARSET;
            w.lfOutPrecision = lplf->lfOutPrecision; w.lfClipPrecision = lplf->lfClipPrecision;
            w.lfQuality = lplf->lfQuality; w.lfPitchAndFamily = lplf->lfPitchAndFamily;
            wcsncpy_s(w.lfFaceName, LF_FACESIZE, L"Microsoft YaHei", _TRUNCATE);
            return g_orig_CreateFontIndirectW(&w);
        }
    }
    return g_orig_CreateFontIndirectA_wf(lplf);
}

HFONT get_or_create_yahei_font_for_dc(HDC hdc) {
    if (!hdc || !g_orig_CreateFontIndirectW) return nullptr;
    HGDIOBJ cur_obj = GetCurrentObject(hdc, OBJ_FONT);
    LOGFONTW lf{};
    if (!cur_obj || GetObjectW(cur_obj, sizeof(lf), &lf) != sizeof(lf)) return nullptr;
    if (lf.lfCharSet == SYMBOL_CHARSET || wolf_is_symbol_font_w(lf.lfFaceName) ||
        _wcsicmp(lf.lfFaceName, L"Microsoft YaHei") == 0) {
        return nullptr;
    }
    uint64_t key =
        (static_cast<uint64_t>(static_cast<uint32_t>(lf.lfHeight)) << 32) |
        (static_cast<uint64_t>(static_cast<uint16_t>(lf.lfWeight)) << 16) |
        (static_cast<uint64_t>(lf.lfItalic ? 1u : 0u) << 8) |
        static_cast<uint64_t>(lf.lfQuality);
    std::lock_guard<std::mutex> flk(g_yahei_font_mu);
    auto it = g_yahei_font_cache.find(key);
    if (it != g_yahei_font_cache.end()) return it->second;
    if (g_yahei_font_cache.size() >= 64) return nullptr;
    LOGFONTW ylf = lf;
    ylf.lfCharSet = GB2312_CHARSET;
    ylf.lfWidth = 0;
    wcsncpy_s(ylf.lfFaceName, LF_FACESIZE, L"Microsoft YaHei", _TRUNCATE);
    HFONT yahei = g_orig_CreateFontIndirectW(&ylf);
    if (yahei) g_yahei_font_cache.emplace(key, yahei);
    return yahei;
}

DWORD WINAPI hook_wolf_GetGlyphOutlineW(
    HDC hdc,
    UINT uChar,
    UINT fuFormat,
    LPGLYPHMETRICS lpgm,
    DWORD cjBuffer,
    LPVOID pvBuffer,
    const MAT2* lpmat2
) {
    if (!g_orig_GetGlyphOutlineW) return GDI_ERROR;
    if (g_trans_enabled.load(std::memory_order_relaxed) && uChar >= 0x2000 && hdc) {
        TlsGuard guard(g_tls_in_glyph);
        if (guard.entered) {
            HFONT yahei = get_or_create_yahei_font_for_dc(hdc);
            if (yahei) {
                HGDIOBJ prev = SelectObject(hdc, yahei);
                DWORD rc = g_orig_GetGlyphOutlineW(hdc, uChar, fuFormat, lpgm, cjBuffer, pvBuffer, lpmat2);
                SelectObject(hdc, prev);
                return rc;
            }
        }
    }
    return g_orig_GetGlyphOutlineW(hdc, uChar, fuFormat, lpgm, cjBuffer, pvBuffer, lpmat2);
}

BOOL WINAPI hook_wolf_TextOutW(HDC hdc, int x, int y, LPCWSTR lpString, int c) {
    if (!g_orig_TextOutW) return FALSE;
    if (g_trans_enabled.load(std::memory_order_relaxed) && hdc && lpString && c > 0) {
        bool has_cjk = false;
        int limit = (std::min)(c, 512);
        for (int i = 0; i < limit; ++i) {
            if (lpString[i] >= 0x2000) { has_cjk = true; break; }
        }
        if (has_cjk) {
            TlsGuard guard(g_tls_in_textout);
            if (guard.entered) {
                HFONT yahei = get_or_create_yahei_font_for_dc(hdc);
                if (yahei) {
                    HGDIOBJ prev = SelectObject(hdc, yahei);
                    BOOL rc = g_orig_TextOutW(hdc, x, y, lpString, c);
                    SelectObject(hdc, prev);
                    return rc;
                }
            }
        }
    }
    return g_orig_TextOutW(hdc, x, y, lpString, c);
}

void install_wolf_gdi_and_title_hooks() {
    MH_STATUS mst = MH_Initialize();
    if (mst != MH_OK && mst != MH_ERROR_ALREADY_INITIALIZED) return;
    HMODULE gdi = GetModuleHandleW(L"gdi32.dll");
    if (gdi) {
        if (auto p = GetProcAddress(gdi, "CreateFontW")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_CreateFontW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontW));
        if (auto p = GetProcAddress(gdi, "CreateFontA")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_CreateFontA), reinterpret_cast<LPVOID*>(&g_orig_CreateFontA));
        if (auto p = GetProcAddress(gdi, "CreateFontIndirectW")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_CreateFontIndirectW), reinterpret_cast<LPVOID*>(&g_orig_CreateFontIndirectW));
        if (auto p = GetProcAddress(gdi, "CreateFontIndirectA")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_CreateFontIndirectA), reinterpret_cast<LPVOID*>(&g_orig_CreateFontIndirectA_wf));
        if (auto p = GetProcAddress(gdi, "GetGlyphOutlineW")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_GetGlyphOutlineW), reinterpret_cast<LPVOID*>(&g_orig_GetGlyphOutlineW));
        if (auto p = GetProcAddress(gdi, "TextOutW")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_wolf_TextOutW), reinterpret_cast<LPVOID*>(&g_orig_TextOutW));
    }
    HMODULE user32 = GetModuleHandleW(L"user32.dll");
    if (user32) {
        if (auto p = GetProcAddress(user32, "SetWindowTextW")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_SetWindowTextW), reinterpret_cast<LPVOID*>(&g_orig_SetWindowTextW));
        if (auto p = GetProcAddress(user32, "SetWindowTextA")) MH_CreateHook(reinterpret_cast<LPVOID>(p), reinterpret_cast<LPVOID>(&hook_SetWindowTextA), reinterpret_cast<LPVOID*>(&g_orig_SetWindowTextA));
    }
    MH_EnableHook(MH_ALL_HOOKS);
}

// ============================================================================
// C-only SEH helpers (no C++ unwinding objects inside __try)
// ============================================================================

static int seh_wolf_str_assign_cstr(
    uintptr_t fn_addr,
    uintptr_t str_obj,
    const char* cstr,
    size_t len,
    bool takes_len
) {
    if (fn_addr == 0 || str_obj < 0x10000 || !cstr) return 0;
    __try {
        if (takes_len) {
            auto fn = reinterpret_cast<WolfStrAssignCStrLen_t>(fn_addr);
            fn(reinterpret_cast<void*>(str_obj), cstr, len);
        } else {
            auto fn = reinterpret_cast<WolfStrAssignCStr_t>(fn_addr);
            fn(reinterpret_cast<void*>(str_obj), cstr);
        }
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

static int seh_wolf_reset_text(uintptr_t fn_addr, uintptr_t self_this) {
    if (fn_addr == 0 || self_this < 0x10000) return 0;
    __try {
        auto fn = reinterpret_cast<WolfResetText_t>(fn_addr);
        fn(reinterpret_cast<void*>(self_this));
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

static int seh_write_f64(uintptr_t addr, double val) {
    if (addr < 0x10000) return 0;
    __try {
        *reinterpret_cast<double*>(addr) = val;
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

#if defined(_M_IX86)
static __declspec(noinline) int __cdecl dx_call_read_ltcg(void* fn, void* buf, int sz, int handle) {
    int res = 0;
    __asm {
        mov eax, fn
        mov ecx, buf
        mov edx, sz
        push handle
        call eax
        add esp, 4
        mov res, eax
    }
    return res;
}
#endif

static int seh_dx_read_file(
    DxFileReadOpen_t fn_open,
    DxFileReadSize_t fn_size,
    DxFileReadRead_t fn_read,
    DxFileReadClose_t fn_close,
    bool is_ltcg,
    const char* path,
    uint8_t** out_buf,
    uint32_t* out_len
) {
    if (!out_buf || !out_len) return 0;
    *out_buf = nullptr;
    *out_len = 0;
    if (!fn_open || !fn_size || !fn_read || !fn_close || !path || !*path) return 0;
    uint8_t* mem = nullptr;
    __try {
        int h = 0;
        int64_t sz64 = 0;
        int nread = 0;
#if defined(_M_IX86)
        if (is_ltcg) {
            h = reinterpret_cast<DxFileReadOpenLtcg_t>(fn_open)(path);
            if (h <= 0) return 0;
            sz64 = reinterpret_cast<DxFileReadSizeLtcg_t>(fn_size)(path);
            if (sz64 <= 0 || sz64 > 32LL * 1024LL * 1024LL) {
                reinterpret_cast<DxFileReadCloseLtcg_t>(fn_close)(h);
                return 0;
            }
            uint32_t sz = static_cast<uint32_t>(sz64);
            mem = static_cast<uint8_t*>(HeapAlloc(GetProcessHeap(), 0, sz));
            if (!mem) {
                reinterpret_cast<DxFileReadCloseLtcg_t>(fn_close)(h);
                return 0;
            }
            nread = dx_call_read_ltcg(reinterpret_cast<void*>(fn_read), mem, static_cast<int>(sz), h);
            reinterpret_cast<DxFileReadCloseLtcg_t>(fn_close)(h);
            if (nread <= 0) {
                HeapFree(GetProcessHeap(), 0, mem);
                mem = nullptr;
                return 0;
            }
            uint32_t actual = (static_cast<uint32_t>(nread) < sz) ? static_cast<uint32_t>(nread) : sz;
            *out_buf = mem;
            *out_len = actual;
            mem = nullptr;
            return 1;
        }
#else
        (void)is_ltcg;
#endif
        h = fn_open(path, 0);
        if (h <= 0) return 0;
        sz64 = fn_size(path);
        if (sz64 <= 0 || sz64 > 32LL * 1024LL * 1024LL) {
            fn_close(h);
            return 0;
        }
        uint32_t sz = static_cast<uint32_t>(sz64);
        mem = static_cast<uint8_t*>(HeapAlloc(GetProcessHeap(), 0, sz));
        if (!mem) {
            fn_close(h);
            return 0;
        }
        nread = fn_read(mem, static_cast<int>(sz), h);
        fn_close(h);
        if (nread <= 0) {
            HeapFree(GetProcessHeap(), 0, mem);
            mem = nullptr;
            return 0;
        }
        uint32_t actual = (static_cast<uint32_t>(nread) < sz) ? static_cast<uint32_t>(nread) : sz;
        *out_buf = mem;
        *out_len = actual;
        mem = nullptr;
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        if (mem) {
            HeapFree(GetProcessHeap(), 0, mem);
            mem = nullptr;
        }
        *out_buf = nullptr;
        *out_len = 0;
        return 0;
    }
}

uint32_t wolf_runtime_charcode() {
    if (g_wolf_charcode_addr != 0) {
        uint32_t cc = 0;
        if (okm::safe_read_u32(g_wolf_charcode_addr, cc) &&
            (cc == 65001u || cc == 932u || cc == 936u || cc == 949u || cc == 950u)) {
            return cc;
        }
    }
    return 0;
}

bool wolf_is_runtime_utf8() {
    uint32_t cc = wolf_runtime_charcode();
    if (cc == 65001u) return true;
    if (cc != 0) return false;
    return true;
}

std::string wolf_encode_runtime_str(const std::string& utf8, bool hint_cp932) {
    uint32_t cc = wolf_runtime_charcode();
    if (cc == 65001u) return utf8;
    if (cc == 932u) return utf8_to_cp932(utf8);
    if (cc == 0 && hint_cp932) return utf8_to_cp932(utf8);
    return utf8;
}

bool wolf_write_std_string(uintptr_t str_addr, const std::string& encoded) {
    if (str_addr < 0x10000) return false;
    if (g_wolf_str_assign_cstr != 0) {
        if (seh_wolf_str_assign_cstr(g_wolf_str_assign_cstr, str_addr, encoded.c_str(),
                                     encoded.size(), g_wolf_str_assign_takes_len)) {
            return true;
        }
    }
    return write_msvc_string_trans(str_addr, encoded, false);
}

std::string normalize_lf(const std::string& s) {
    std::string out;
    out.reserve(s.size());
    for (size_t i = 0; i < s.size(); ++i) {
        if (s[i] == '\r' && i + 1 < s.size() && s[i + 1] == '\n') continue;
        out.push_back(s[i]);
    }
    return out;
}

std::string to_crlf(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (size_t i = 0; i < s.size(); ++i) {
        if (s[i] == '\n' && (i == 0 || s[i - 1] != '\r')) out.push_back('\r');
        out.push_back(s[i]);
    }
    return out;
}

// Assumes g_trans_mu is held
bool wolf_lookup_translation_locked(const std::string& u8, std::string& out_tr) {
    auto it = g_trans_dict.find(u8);
    if (it != g_trans_dict.end() && !it->second.empty()) {
        out_tr = it->second;
        return true;
    }
    bool has_cr = (u8.find('\r') != std::string::npos);
    bool has_lf = (u8.find('\n') != std::string::npos);
    if (has_cr) {
        std::string lf = normalize_lf(u8);
        auto it2 = g_trans_dict.find(lf);
        if (it2 != g_trans_dict.end() && !it2->second.empty()) {
            out_tr = to_crlf(it2->second);
            return true;
        }
    } else if (has_lf) {
        std::string crlf = to_crlf(u8);
        auto it2 = g_trans_dict.find(crlf);
        if (it2 != g_trans_dict.end() && !it2->second.empty()) {
            out_tr = normalize_lf(it2->second);
            return true;
        }
    }
    // Line-by-line fallback for multiline dialogues/choices:
    // require ALL translatable lines to have a translation so we never render half-JP / half-CN.
    if (has_lf) {
        std::string joined;
        bool any_hit = false;
        bool all_translatable_hit = true;
        size_t ls = 0;
        while (ls <= u8.size()) {
            size_t nl = u8.find('\n', ls);
            if (nl == std::string::npos) nl = u8.size();
            bool had_cr = (nl > ls && u8[nl - 1] == '\r');
            std::string seg = u8.substr(ls, had_cr ? (nl - ls - 1) : (nl - ls));
            auto lit = g_trans_dict.find(seg);
            if (lit != g_trans_dict.end() && !lit->second.empty()) {
                joined += lit->second;
                any_hit = true;
            } else if (!wolf_is_translatable_candidate(seg)) {
                joined += seg;
            } else {
                all_translatable_hit = false;
                break;
            }
            if (had_cr) joined.push_back('\r');
            if (nl < u8.size()) joined.push_back('\n');
            if (nl == u8.size()) break;
            ls = nl + 1;
        }
        if (any_hit && all_translatable_hit) {
            out_tr = std::move(joined);
            return true;
        }
    }
    return false;
}

std::string wolf_extract_cjk_sig(const std::string& raw) {
    std::string u8 = wolf_bytes_to_utf8(raw);
    std::wstring w = utf8_to_wide(u8);
    std::wstring sig;
    for (wchar_t c : w) {
        if ((c >= 0x3040 && c <= 0x30FF) || (c >= 0x3400 && c <= 0x9FFF) ||
            (c >= 0xFF01 && c <= 0xFF9F)) {
            sig.push_back(c);
            if (sig.size() >= 96) break;
        }
    }
    return wide_to_utf8(sig);
}

size_t wolf_count_lf(const std::string& s) {
    size_t c = 0;
    for (char ch : s) {
        if (ch == '\n') ++c;
    }
    return c;
}

std::string wolf_extract_leading_bin_ctrl_prefix(
    const std::string& cur_raw,
    const std::string& orig_plain_u8,
    bool hint_cp932
) {
    if (cur_raw.empty() || cur_raw[0] != '\x01') return {};
    // Primary anchor: first non-whitespace UTF-8 character of stripped original text encoded in runtime charset
    size_t pos = 0;
    while (pos < orig_plain_u8.size() &&
           (orig_plain_u8[pos] == ' ' || orig_plain_u8[pos] == '\t' ||
            orig_plain_u8[pos] == '\r' || orig_plain_u8[pos] == '\n')) {
        ++pos;
    }
    if (pos < orig_plain_u8.size()) {
        unsigned char b = static_cast<unsigned char>(orig_plain_u8[pos]);
        size_t cp_len = 1;
        if ((b & 0xE0u) == 0xC0u) cp_len = 2;
        else if ((b & 0xF0u) == 0xE0u) cp_len = 3;
        else if ((b & 0xF8u) == 0xF0u) cp_len = 4;
        if (pos + cp_len <= orig_plain_u8.size()) {
            std::string first_cp = wolf_encode_runtime_str(orig_plain_u8.substr(pos, cp_len), hint_cp932);
            if (!first_cp.empty()) {
                size_t search_lim = (std::min)(cur_raw.size(), static_cast<size_t>(64));
                size_t found = cur_raw.substr(0, search_lim).find(first_cp, 1);
                if (found != std::string::npos && found > 0) {
                    return cur_raw.substr(0, found);
                }
            }
        }
    }
    // Fallback opcode walker for 0x01 <sub?> <op> [...]
    size_t p = 0;
    while (p + 2 < cur_raw.size() && cur_raw[p] == '\x01') {
        uint8_t op = static_cast<uint8_t>(cur_raw[p + 2]);
        size_t step = 3;
        if (op == 2 || op == 12) step = 7;
        else if (op == 3 || op == 4) step = 6;
        else if (op == 7) step = 4;
        if (p + step > cur_raw.size()) break;
        p += step;
    }
    return cur_raw.substr(0, p);
}

bool wolf_apply_strdraw_text_preserve_disp(uintptr_t self_this, const std::string& encoded) {
    double old_disp = 0.0;
    okm::safe_read_bytes(self_this + 0x78, &old_disp, sizeof(old_disp));
    if (!wolf_write_std_string(self_this + 0x18, encoded)) return false;
    if (g_wolf_reset_text_fn != 0 && g_wolf_reset_has_disp_fields) {
        if (seh_wolf_reset_text(g_wolf_reset_text_fn, self_this) && old_disp >= 1.0) {
            double target_disp = (old_disp > 100000.0)
                ? old_disp
                : (std::max)(old_disp, static_cast<double>(encoded.size()) + 64.0);
            seh_write_f64(self_this + 0x78, target_disp);
            seh_write_f64(self_this + 0x80, target_disp);
        }
    }
    return true;
}

void wolf_decrypt_3pass_buf(uint8_t* buf, size_t len, size_t start_off, uint8_t s0, uint8_t s1, uint8_t s2) {
    if (!buf || start_off >= len || (s0 | s1 | s2) == 0) return;
    const uint8_t seeds[3] = { s0, s1, s2 };
    const size_t steps[3] = { 1, 2, 5 };
    for (int pass = 0; pass < 3; ++pass) {
        uint32_t st = static_cast<uint32_t>(seeds[pass]);
        size_t step = steps[pass];
        for (size_t i = start_off; i < len; i += step) {
            st = st * 214013u + 2531011u;
            int32_t r = static_cast<int32_t>((st >> 16) & 0x7FFFu);
            buf[i] ^= static_cast<uint8_t>(r >> 12);
        }
    }
}

template <typename Fn>
size_t scan_wolf_dat_strings(const uint8_t* buf, size_t len, bool is_mps, const std::string& ctx, Fn&& push_item) {
    if (!buf || len < 16) return 0;
    size_t min_hdr = is_mps ? 0x14u : 0x0Au;
    bool is_plain_wolf = (len > min_hdr && buf[1] == 'W' && buf[4] == 'O' && buf[5] == 'L' && buf[7] == 'F');
    bool is_pro_wolf = (len > min_hdr && buf[1] == 'P' && buf[5] == 'T' && buf[7] == 'K');
    bool force_utf8 = (len > 6 && buf[6] == 'U');
    bool has_seeds = (len > min_hdr && (buf[0] | buf[3] | buf[9]) != 0);

    auto collect_from = [&](const uint8_t* data, size_t dlen, size_t start_pos, std::vector<std::string>& out_list) {
        size_t i = start_pos;
        while (i + 6 <= dlen) {
            uint32_t slen = 0;
            std::memcpy(&slen, data + i, 4);
            if (slen >= 2 && slen <= 2000 && i + 4 + slen <= dlen && data[i + 4 + slen - 1] == 0) {
                const uint8_t* p = data + i + 4;
                size_t plen = slen - 1;
                bool ok_bytes = (plen > 0);
                for (size_t k = 0; k < plen; ++k) {
                    uint8_t b = p[k];
                    if (b < 0x20 && b != '\n' && b != '\r' && b != '\t') {
                        ok_bytes = false;
                        break;
                    }
                }
                if (ok_bytes) {
                    std::string raw(reinterpret_cast<const char*>(p), plen);
                    std::string u8 = (force_utf8 && is_valid_utf8(raw)) ? raw : wolf_bytes_to_utf8(raw);
                    if (wolf_is_translatable_candidate(u8)) {
                        out_list.push_back(std::move(u8));
                    }
                    i += 4 + slen;
                    continue;
                }
            }
            ++i;
        }
    };

    std::vector<std::string> chosen;
    if (is_plain_wolf || !has_seeds) {
        collect_from(buf, len, min_hdr, chosen);
    } else if (is_pro_wolf) {
        std::vector<uint8_t> work(buf, buf + len);
        wolf_decrypt_3pass_buf(work.data(), work.size(), min_hdr, work[0], work[3], work[9]);
        collect_from(work.data(), work.size(), min_hdr, chosen);
    } else {
        std::vector<std::string> raw_list, dec_list;
        collect_from(buf, len, min_hdr, raw_list);
        std::vector<uint8_t> work(buf, buf + len);
        wolf_decrypt_3pass_buf(work.data(), work.size(), min_hdr, work[0], work[3], work[9]);
        collect_from(work.data(), work.size(), min_hdr, dec_list);
        chosen = (dec_list.size() > raw_list.size()) ? std::move(dec_list) : std::move(raw_list);
    }

    size_t added = 0;
    for (const auto& s : chosen) {
        if (push_item(s, ctx)) ++added;
    }
    return added;
}

bool wolf_has_dynamic_value_codes(const std::string& s) {
    for (size_t i = 0; i + 2 < s.size(); ++i) {
        if (s[i] != '\\') continue;
        size_t p = i + 1;
        while (p < s.size() && std::isalpha(static_cast<unsigned char>(s[p]))) ++p;
        if (p > i + 1 && p < s.size() && s[p] == '[') {
            std::string tag = to_lower_str(s.substr(i + 1, p - (i + 1)));
            if (tag == "v" || tag == "s" || tag == "cself" || tag == "self" ||
                tag == "udb" || tag == "cdb" || tag == "sdb" || tag == "sys" ||
                tag == "i" || tag == "at" || tag == "ax" || tag == "ay" || tag == "slot") {
                return true;
            }
        }
    }
    return false;
}

std::vector<std::string> wolf_extract_static_cjk_frags(const std::string& s) {
    std::vector<std::string> frags;
    std::string cur;
    auto flush = [&]() {
        if (!cur.empty()) {
            std::string sig = wolf_extract_cjk_sig(cur);
            if (sig.size() >= 6) frags.push_back(std::move(sig));
            cur.clear();
        }
    };
    size_t i = 0;
    const size_t n = s.size();
    while (i < n) {
        if (s[i] == '\\' && i + 1 < n && std::isalpha(static_cast<unsigned char>(s[i + 1]))) {
            size_t tag_end = i + 2;
            while (tag_end < n && std::isalpha(static_cast<unsigned char>(s[tag_end]))) ++tag_end;
            if (tag_end < n && s[tag_end] == '[') {
                size_t close = s.find(']', tag_end + 1);
                if (close != std::string::npos) {
                    std::string tag = to_lower_str(s.substr(i + 1, tag_end - (i + 1)));
                    if (tag == "r") {
                        std::string inner = s.substr(tag_end + 1, close - (tag_end + 1));
                        size_t comma = inner.find(',');
                        cur += (comma != std::string::npos) ? inner.substr(0, comma) : inner;
                    } else if (tag == "v" || tag == "s" || tag == "cself" || tag == "self" ||
                               tag == "udb" || tag == "cdb" || tag == "sdb" || tag == "sys" ||
                               tag == "i" || tag == "at" || tag == "ax" || tag == "ay" || tag == "slot") {
                        flush();
                    }
                    i = close + 1;
                    continue;
                }
            }
        }
        cur.push_back(s[i]);
        ++i;
    }
    flush();
    return frags;
}

bool wolf_matches_frags_in_order(const std::string& hay_sig, const std::vector<std::string>& frags) {
    if (frags.empty() || hay_sig.empty()) return false;
    size_t pos = 0;
    size_t matched_bytes = 0;
    for (const auto& f : frags) {
        size_t found = hay_sig.find(f, pos);
        if (found == std::string::npos) return false;
        pos = found + f.size();
        matched_bytes += f.size();
    }
    return matched_bytes >= 6;
}

bool dx_read_wolf_file(const std::string& rel_path, std::vector<uint8_t>& out_buf) {
    out_buf.clear();
    if (!g_dx_fileread_open || !g_dx_fileread_size || !g_dx_fileread_read || !g_dx_fileread_close) {
        return false;
    }
    auto try_open = [&](const std::string& p) -> bool {
        if (p.empty()) return false;
        std::lock_guard<std::mutex> lk(g_dx_fs_mu);
        uint8_t* mem = nullptr;
        uint32_t len = 0;
        if (!seh_dx_read_file(g_dx_fileread_open, g_dx_fileread_size, g_dx_fileread_read, g_dx_fileread_close,
                              g_dx_fileread_ltcg, p.c_str(), &mem, &len) || !mem || len == 0) {
            return false;
        }
        out_buf.assign(mem, mem + len);
        HeapFree(GetProcessHeap(), 0, mem);
        return true;
    };
    std::string primary = wolf_is_runtime_utf8() ? rel_path : utf8_to_cp932(rel_path);
    if (try_open(primary)) return true;
    bool has_non_ascii = false;
    for (unsigned char c : rel_path) { if (c >= 0x80) { has_non_ascii = true; break; } }
    if (has_non_ascii) {
        std::string alt = wolf_is_runtime_utf8() ? utf8_to_cp932(rel_path) : rel_path;
        if (alt != primary && try_open(alt)) return true;
    }
    return false;
}

#if defined(_M_IX86)
bool is_plausible_utf16_at(uint32_t va, uint32_t slen) {
    if (va < 0x10000 || slen == 0 || slen > 512) return false;
    std::vector<wchar_t> buf(slen + 1, L'\0');
    if (!okm::safe_read_bytes(static_cast<uintptr_t>(va), buf.data(), (slen + 1) * sizeof(wchar_t))) return false;
    if (buf[0] == L'\0' || buf[slen] != L'\0') return false;
    for (uint32_t i = 0; i < slen; ++i) {
        wchar_t c = buf[i];
        if (c == 0xFFFF || (c < 0x20 && c != L'\n' && c != L'\r' && c != L'\t')) return false;
    }
    return true;
}

void try_calibrate_dx_stack(const uintptr_t* entry_esp) {
    if (g_dx_stack_calibrated.load(std::memory_order_relaxed)) return;
    std::vector<uint32_t> vals(37, 0);
    for (uint32_t i = 1; i <= 36; ++i) {
        okm::safe_read_u32(reinterpret_cast<uintptr_t>(entry_esp) + i * 4, vals[i]);
    }
    std::lock_guard<std::mutex> clk(g_dx_cal_mu);
    if (g_dx_stack_calibrated.load(std::memory_order_relaxed)) return;

    auto record_vote = [&](uint32_t i, uint32_t j, uint32_t slen) -> bool {
        uint32_t key = (i << 8) | j;
        auto& st = g_dx_cal_votes[key];
        if (slen >= 2 || st.second != slen) {
            st.first++;
            st.second = slen;
        }
        int needed = ((i == 8 && j == 15) || (i == 17 && j == 24)) ? 2 : 3;
        if (st.first >= needed) {
            g_dx_str_off = i * 4;
            g_dx_len_off = j * 4;
            g_dx_stack_calibrated.store(true, std::memory_order_release);
            okm::write_early_hook_log(
                "wolf",
                "DXLib WCHAR_T stack calibrated: str_off=" + hex_u32(g_dx_str_off) +
                " len_off=" + hex_u32(g_dx_len_off)
            );
            return true;
        }
        return false;
    };

    if (vals[17] >= 0x10000 && vals[24] >= 1 && vals[24] <= 512 && is_plausible_utf16_at(vals[17], vals[24])) {
        if (record_vote(17, 24, vals[24])) return;
    }
    if (vals[8] >= 0x10000 && vals[15] >= 1 && vals[15] <= 512 && is_plausible_utf16_at(vals[8], vals[15])) {
        if (record_vote(8, 15, vals[15])) return;
    }
    for (uint32_t i = 1; i <= 36; ++i) {
        if (vals[i] < 0x10000) continue;
        for (uint32_t j = i + 1; j <= 36; ++j) {
            if (vals[j] >= 1 && vals[j] <= 512 && is_plausible_utf16_at(vals[i], vals[j])) {
                if (record_vote(i, j, vals[j])) return;
            }
        }
    }
}

// ============================================================================
// Stage 1 Hook: WolfParseSpecialChars (BEFORE \v[n]/\s[n]/\c[n] -> 0x01)
// Stage 2 Hook: CStrDraw::Draw (per-frame message/choice/picture/HUD redraw)
// ============================================================================

void __stdcall wolf_intercept_parse_enter(uintptr_t* entry_esp) {
    if (!entry_esp || !g_trans_enabled.load(std::memory_order_relaxed)) return;
    TlsGuard guard(g_tls_in_parse);
    if (!guard.entered) return;

    uintptr_t str_addr = reinterpret_cast<uintptr_t>(entry_esp) + g_wolf_parse_str_off;
    std::string raw;
    if (!read_msvc_string_raw(str_addr, raw) || raw.empty()) return;
    bool hint_cp932 = !is_valid_utf8(raw);
    std::string u8 = wolf_bytes_to_utf8(raw);
    if (u8.empty()) return;

    // Preserve optional leading "@123\n" face graphic prefix if present
    std::string face_prefix;
    std::string body_u8 = u8;
    if (u8.size() >= 2 && u8[0] == '@' && std::isdigit(static_cast<unsigned char>(u8[1]))) {
        size_t p = 1;
        while (p < u8.size() && std::isdigit(static_cast<unsigned char>(u8[p]))) ++p;
        if (p < u8.size() && u8[p] == '\r') ++p;
        if (p < u8.size() && u8[p] == '\n') {
            face_prefix = u8.substr(0, p + 1);
            body_u8 = u8.substr(p + 1);
        }
    }

    bool is_msg = false;
    uint32_t msg_flag = 0;
    if (g_wolf_parse_str_off >= 4 &&
        okm::safe_read_u32(reinterpret_cast<uintptr_t>(entry_esp) + g_wolf_parse_str_off - 4, msg_flag)) {
        is_msg = ((msg_flag & 0xFFu) != 0);
    }

    std::string tr_u8;
    bool hit = false;
    bool already_output = false;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        if (g_trans_outputs_raw.count(raw) > 0 || g_trans_outputs_raw.count(u8) > 0 ||
            (!body_u8.empty() && g_trans_outputs_raw.count(body_u8) > 0)) {
            already_output = true;
        } else if (wolf_lookup_translation_locked(u8, tr_u8)) {
            hit = true;
        } else if (!face_prefix.empty() && !body_u8.empty() && wolf_lookup_translation_locked(body_u8, tr_u8)) {
            tr_u8 = face_prefix + tr_u8;
            hit = true;
        }
    }

    if (hit && !tr_u8.empty()) {
        std::string encoded = wolf_encode_runtime_str(tr_u8, hint_cp932);
        if (wolf_write_std_string(str_addr, encoded)) {
            std::string stripped_tr = strip_wolf_control_codes_u8(tr_u8);
            std::string out_sig = wolf_extract_cjk_sig(stripped_tr);
            auto out_frags = wolf_extract_static_cjk_frags(tr_u8);
            size_t out_nl = wolf_count_lf(tr_u8);
            bool out_dyn = wolf_has_dynamic_value_codes(tr_u8);
            {
                std::lock_guard<std::mutex> lk(g_trans_mu);
                g_trans_outputs_raw.insert(encoded);
                g_trans_outputs_raw.insert(tr_u8);
                if (!out_sig.empty()) g_trans_output_sigs.insert(out_sig);
            }
            if (!out_sig.empty() || !out_frags.empty()) {
                std::lock_guard<std::mutex> slk(g_strdraw_mu);
                if (g_recent_parse_hits.size() >= 64) g_recent_parse_hits.pop_front();
                g_recent_parse_hits.push_back(ParseHitRecord{ std::move(out_sig), std::move(out_frags), out_nl, out_dyn });
                for (auto it = g_recent_parse_misses.begin(); it != g_recent_parse_misses.end(); ) {
                    if (it->raw_u8 == u8 || (!body_u8.empty() && it->raw_u8 == body_u8)) {
                        it = g_recent_parse_misses.erase(it);
                    } else {
                        ++it;
                    }
                }
            }
            g_trans_hits.fetch_add(1, std::memory_order_relaxed);
        }
    } else if (already_output) {
        std::string stripped_out = strip_wolf_control_codes_u8(u8);
        std::string out_sig = wolf_extract_cjk_sig(stripped_out);
        auto out_frags = wolf_extract_static_cjk_frags(u8);
        size_t out_nl = wolf_count_lf(u8);
        bool out_dyn = wolf_has_dynamic_value_codes(u8);
        if (!out_sig.empty() || !out_frags.empty()) {
            std::lock_guard<std::mutex> slk(g_strdraw_mu);
            if (g_recent_parse_hits.size() >= 64) g_recent_parse_hits.pop_front();
            g_recent_parse_hits.push_back(ParseHitRecord{ std::move(out_sig), std::move(out_frags), out_nl, out_dyn });
            for (auto it = g_recent_parse_misses.begin(); it != g_recent_parse_misses.end(); ) {
                if (it->raw_u8 == u8 || (!body_u8.empty() && it->raw_u8 == body_u8)) {
                    it = g_recent_parse_misses.erase(it);
                } else {
                    ++it;
                }
            }
        }
    } else if (wolf_is_translatable_candidate(u8)) {
        g_trans_misses.fetch_add(1, std::memory_order_relaxed);
        const std::string& cap_str = (!face_prefix.empty() && !body_u8.empty()) ? body_u8 : u8;
        wolf_queue_capture(cap_str, is_msg ? "wolf.message" : "wolf.parse");
        std::string sig = wolf_extract_cjk_sig(strip_wolf_control_codes_u8(cap_str));
        auto frags = wolf_extract_static_cjk_frags(cap_str);
        bool has_dyn = wolf_has_dynamic_value_codes(cap_str);
        size_t cap_nl = wolf_count_lf(cap_str);
        if (sig.size() >= 3 || !frags.empty()) {
            std::lock_guard<std::mutex> slk(g_strdraw_mu);
            if (g_recent_parse_misses.size() >= 64) g_recent_parse_misses.pop_front();
            g_recent_parse_misses.push_back(ParseMissRecord{ std::move(sig), std::move(frags), cap_str, has_dyn, cap_nl });
        }
    }

    uint32_t dc = g_parse_diag_count.fetch_add(1, std::memory_order_relaxed);
    if (dc < 15) {
        std::string preview = u8;
        if (preview.size() > 80) preview.resize(80);
        okm::write_early_hook_log(
            "wolf",
            "parse[" + std::to_string(dc) + "] " +
            (hit ? "HIT" : (already_output ? "OUT" : "MISS")) +
            " msg=" + (is_msg ? "1" : "0") + " text=" + preview
        );
    }
}

__declspec(naked) void hook_wolf_parse_naked() {
    __asm {
        pushad
        pushfd
        sub esp, 128
        movups [esp], xmm0
        movups [esp+16], xmm1
        movups [esp+32], xmm2
        movups [esp+48], xmm3
        movups [esp+64], xmm4
        movups [esp+80], xmm5
        movups [esp+96], xmm6
        movups [esp+112], xmm7
        lea eax, [esp + 164]
        push eax
        call wolf_intercept_parse_enter
        movups xmm0, [esp]
        movups xmm1, [esp+16]
        movups xmm2, [esp+32]
        movups xmm3, [esp+48]
        movups xmm4, [esp+64]
        movups xmm5, [esp+80]
        movups xmm6, [esp+96]
        movups xmm7, [esp+112]
        add esp, 128
        popfd
        popad
        jmp dword ptr [g_orig_wolf_parse]
    }
}

void __stdcall wolf_intercept_strdraw(uintptr_t self_this) {
    if (self_this < 0x10000) return;
    TlsGuard guard(g_tls_in_strdraw);
    if (!guard.entered) return;

    uintptr_t str_in_addr = self_this + 0x18;

    std::string cur_raw;
    if (!read_msvc_string_raw(str_in_addr, cur_raw) || cur_raw.empty()) return;

    if (!g_trans_enabled.load(std::memory_order_relaxed)) {
        std::string orig_raw;
        {
            std::lock_guard<std::mutex> slk(g_strdraw_mu);
            auto it = g_strdraw_orig.find(self_this);
            if (it == g_strdraw_orig.end()) return;
            if (it->second.applied_raw == cur_raw) {
                orig_raw = std::move(it->second.orig_raw);
            }
            g_strdraw_orig.erase(it);
        }
        if (!orig_raw.empty()) {
            wolf_apply_strdraw_text_preserve_disp(self_this, orig_raw);
        }
        return;
    }

    {
        std::lock_guard<std::mutex> slk(g_strdraw_mu);
        auto it = g_strdraw_orig.find(self_this);
        if (it != g_strdraw_orig.end()) {
            if (it->second.applied_raw == cur_raw) return;
            g_strdraw_orig.erase(it);
        }
    }

    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        if (g_trans_outputs_raw.count(cur_raw) > 0) return;
    }

    size_t cur_nl = wolf_count_lf(cur_raw);
    bool has_bin_ctrl = (cur_raw.find('\x01') != std::string::npos);
    bool hint_cp932 = !is_valid_utf8(cur_raw);
    std::string cur_sig = wolf_extract_cjk_sig(cur_raw);

    // Check if cur_raw is already a Stage-1-translated string (must match nl_count)
    if (!cur_sig.empty()) {
        bool is_recent_hit = false;
        {
            std::lock_guard<std::mutex> slk(g_strdraw_mu);
            for (auto it = g_recent_parse_hits.rbegin(); it != g_recent_parse_hits.rend(); ++it) {
                if (it->nl_count != cur_nl) continue;
                if ((!it->sig.empty() && it->sig == cur_sig) ||
                    (it->has_dynamic && !it->frags.empty() && wolf_matches_frags_in_order(cur_sig, it->frags))) {
                    is_recent_hit = true;
                    break;
                }
            }
        }
        if (is_recent_hit) return;
    }

    // Whole-string Stage 1 miss lookup (require exact nl_count; never substring-match non-dynamic misses)
    bool matched_stage1_miss = false;
    bool miss_has_dynamic = false;
    std::string matched_miss_raw;
    if (!cur_sig.empty()) {
        std::lock_guard<std::mutex> slk(g_strdraw_mu);
        for (auto it = g_recent_parse_misses.rbegin(); it != g_recent_parse_misses.rend(); ++it) {
            if (it->nl_count != cur_nl) continue;
            if (it->has_dynamic) {
                if (!it->frags.empty() && wolf_matches_frags_in_order(cur_sig, it->frags)) {
                    matched_stage1_miss = true;
                    miss_has_dynamic = true;
                    matched_miss_raw = it->raw_u8;
                    break;
                }
            } else if (!it->sig.empty() && it->sig == cur_sig) {
                matched_stage1_miss = true;
                miss_has_dynamic = false;
                matched_miss_raw = it->raw_u8;
                break;
            }
        }
    }

    std::string tr_u8;
    std::string final_encoded;
    bool ready_to_apply = false;

    if (matched_stage1_miss) {
        // Never wipe out dynamic \v[n]/\s[n] values via strip_wolf_control_codes_u8; let Stage 1 handle it natively.
        if (miss_has_dynamic) return;
        {
            std::lock_guard<std::mutex> lk(g_trans_mu);
            if (wolf_lookup_translation_locked(matched_miss_raw, tr_u8)) {
                tr_u8 = strip_wolf_control_codes_u8(tr_u8);
            } else {
                tr_u8.clear();
            }
        }
        if (tr_u8.empty()) return; // Already queued by Stage 1; do not duplicate capture
        std::string body_enc = wolf_encode_runtime_str(tr_u8, hint_cp932);
        if (body_enc.empty()) return;
        std::string bin_prefix = wolf_extract_leading_bin_ctrl_prefix(
            cur_raw, strip_wolf_control_codes_u8(matched_miss_raw), hint_cp932
        );
        final_encoded = bin_prefix + body_enc;
        if (final_encoded == cur_raw) {
            std::lock_guard<std::mutex> lk(g_trans_mu);
            g_trans_outputs_raw.insert(cur_raw);
            return;
        }
        ready_to_apply = true;
    } else if (cur_nl > 0) {
        // Multi-line choice/dialogue container: translate line-by-line ONLY when ALL translatable lines are ready
        std::string joined;
        joined.reserve(cur_raw.size() + 64);
        bool all_ready = true;
        bool any_changed = false;
        size_t ls = 0;
        while (ls <= cur_raw.size()) {
            size_t nl = cur_raw.find('\n', ls);
            if (nl == std::string::npos) nl = cur_raw.size();
            bool had_cr = (nl > ls && cur_raw[nl - 1] == '\r');
            std::string line_raw = cur_raw.substr(ls, had_cr ? (nl - ls - 1) : (nl - ls));
            std::string line_out = line_raw;

            if (!line_raw.empty()) {
                bool line_has_bin = (line_raw.find('\x01') != std::string::npos);
                std::string line_sig = wolf_extract_cjk_sig(line_raw);
                bool line_already_out = false;
                {
                    std::lock_guard<std::mutex> lk(g_trans_mu);
                    if (g_trans_outputs_raw.count(line_raw) > 0) {
                        line_already_out = true;
                    }
                }
                if (!line_already_out && !line_sig.empty()) {
                    std::lock_guard<std::mutex> slk(g_strdraw_mu);
                    for (auto it = g_recent_parse_hits.rbegin(); it != g_recent_parse_hits.rend(); ++it) {
                        if (it->nl_count != 0) continue;
                        if ((!it->sig.empty() && it->sig == line_sig) ||
                            (it->has_dynamic && !it->frags.empty() && wolf_matches_frags_in_order(line_sig, it->frags))) {
                            line_already_out = true;
                            break;
                        }
                    }
                }

                if (!line_already_out) {
                    bool line_miss = false;
                    bool line_dyn = false;
                    std::string line_miss_raw;
                    if (!line_sig.empty()) {
                        std::lock_guard<std::mutex> slk(g_strdraw_mu);
                        for (auto it = g_recent_parse_misses.rbegin(); it != g_recent_parse_misses.rend(); ++it) {
                            if (it->nl_count != 0) continue;
                            if (it->has_dynamic) {
                                if (!it->frags.empty() && wolf_matches_frags_in_order(line_sig, it->frags)) {
                                    line_miss = true;
                                    line_dyn = true;
                                    line_miss_raw = it->raw_u8;
                                    break;
                                }
                            } else if (!it->sig.empty() && it->sig == line_sig) {
                                line_miss = true;
                                line_dyn = false;
                                line_miss_raw = it->raw_u8;
                                break;
                            }
                        }
                    }

                    if (line_miss) {
                        if (line_dyn) return; // Dynamic line: wait for Stage 1
                        std::string ltr;
                        {
                            std::lock_guard<std::mutex> lk(g_trans_mu);
                            if (wolf_lookup_translation_locked(line_miss_raw, ltr)) {
                                ltr = strip_wolf_control_codes_u8(ltr);
                            } else {
                                ltr.clear();
                            }
                        }
                        if (ltr.empty()) {
                            all_ready = false;
                            break;
                        }
                        std::string lenc = wolf_encode_runtime_str(ltr, hint_cp932);
                        if (lenc.empty()) {
                            all_ready = false;
                            break;
                        }
                        std::string lprefix = wolf_extract_leading_bin_ctrl_prefix(
                            line_raw, strip_wolf_control_codes_u8(line_miss_raw), hint_cp932
                        );
                        line_out = lprefix + lenc;
                        if (line_out != line_raw) any_changed = true;
                    } else if (!line_has_bin) {
                        std::string line_u8 = wolf_bytes_to_utf8(line_raw);
                        std::string ltr;
                        bool lhit = false;
                        bool lalready = false;
                        if (!line_u8.empty()) {
                            std::lock_guard<std::mutex> lk(g_trans_mu);
                            if (g_trans_outputs_raw.count(line_u8) > 0 ||
                                (!line_sig.empty() && g_trans_output_sigs.count(line_sig) > 0)) {
                                lalready = true;
                            } else {
                                lhit = wolf_lookup_translation_locked(line_u8, ltr);
                            }
                        }
                        if (!lalready) {
                            if (lhit && !ltr.empty()) {
                                std::string lenc = wolf_encode_runtime_str(ltr, hint_cp932);
                                if (!lenc.empty() && lenc != line_raw) {
                                    line_out = std::move(lenc);
                                    any_changed = true;
                                }
                            } else if (wolf_is_translatable_candidate(line_u8)) {
                                g_trans_misses.fetch_add(1, std::memory_order_relaxed);
                                wolf_queue_capture(line_u8, "wolf.draw");
                                all_ready = false;
                                break;
                            }
                        }
                    } else if (line_sig.size() >= 3) {
                        all_ready = false;
                        break;
                    }
                }
            }

            joined += line_out;
            if (had_cr) joined.push_back('\r');
            if (nl < cur_raw.size()) joined.push_back('\n');
            if (nl == cur_raw.size()) break;
            ls = nl + 1;
        }
        if (!all_ready || !any_changed || joined.empty() || joined == cur_raw) return;
        final_encoded = std::move(joined);
        tr_u8 = wolf_bytes_to_utf8(final_encoded);
        ready_to_apply = true;
    } else if (!has_bin_ctrl) {
        std::string u8 = wolf_bytes_to_utf8(cur_raw);
        if (u8.empty()) return;
        bool already_out = false;
        bool hit = false;
        {
            std::lock_guard<std::mutex> lk(g_trans_mu);
            if (g_trans_outputs_raw.count(u8) > 0 ||
                (!cur_sig.empty() && g_trans_output_sigs.count(cur_sig) > 0)) {
                already_out = true;
            } else {
                hit = wolf_lookup_translation_locked(u8, tr_u8);
            }
        }
        if (already_out) return;
        if (!hit || tr_u8.empty()) {
            if (wolf_is_translatable_candidate(u8)) {
                g_trans_misses.fetch_add(1, std::memory_order_relaxed);
                wolf_queue_capture(u8, "wolf.draw");
            }
            return;
        }
        final_encoded = wolf_encode_runtime_str(tr_u8, hint_cp932);
        if (final_encoded.empty() || final_encoded == cur_raw) return;
        ready_to_apply = true;
    } else {
        return;
    }

    if (!ready_to_apply || final_encoded.empty() || final_encoded == cur_raw) return;

    if (wolf_apply_strdraw_text_preserve_disp(self_this, final_encoded)) {
        {
            std::lock_guard<std::mutex> slk(g_strdraw_mu);
            if (g_strdraw_orig.size() > 2048) g_strdraw_orig.clear();
            g_strdraw_orig[self_this] = StrDrawPatch{ cur_raw, final_encoded };
        }
        {
            std::lock_guard<std::mutex> lk(g_trans_mu);
            g_trans_outputs_raw.insert(final_encoded);
            if (!tr_u8.empty()) g_trans_outputs_raw.insert(tr_u8);
        }
        g_trans_hits.fetch_add(1, std::memory_order_relaxed);
        uint32_t dc = g_strdraw_diag_count.load(std::memory_order_relaxed);
        if (dc < 15) {
            static std::string s_last_diag_preview;
            std::string preview = tr_u8.empty() ? wolf_bytes_to_utf8(final_encoded) : tr_u8;
            if (preview.size() > 80) preview.resize(80);
            bool emit_diag = false;
            {
                std::lock_guard<std::mutex> slk(g_strdraw_mu);
                if (preview != s_last_diag_preview) {
                    s_last_diag_preview = preview;
                    emit_diag = true;
                }
            }
            if (emit_diag) {
                uint32_t idx = g_strdraw_diag_count.fetch_add(1, std::memory_order_relaxed);
                if (idx < 15) {
                    okm::write_early_hook_log(
                        "wolf",
                        "strdraw[" + std::to_string(idx) + "] LIVE-APPLY nl=" + std::to_string(cur_nl) +
                        " reset=" + (g_wolf_reset_has_disp_fields ? "1" : "0") +
                        " text=" + preview
                    );
                }
            }
        }
    }
}

__declspec(naked) void hook_wolf_strdraw_naked() {
    __asm {
        pushad
        pushfd
        sub esp, 128
        movups [esp], xmm0
        movups [esp+16], xmm1
        movups [esp+32], xmm2
        movups [esp+48], xmm3
        movups [esp+64], xmm4
        movups [esp+80], xmm5
        movups [esp+96], xmm6
        movups [esp+112], xmm7
        push ecx
        call wolf_intercept_strdraw
        movups xmm0, [esp]
        movups xmm1, [esp+16]
        movups xmm2, [esp+32]
        movups xmm3, [esp+48]
        movups xmm4, [esp+64]
        movups xmm5, [esp+80]
        movups xmm6, [esp+96]
        movups xmm7, [esp+112]
        add esp, 128
        popfd
        popad
        jmp dword ptr [g_orig_wolf_strdraw]
    }
}

bool discover_wolf_text_and_fs_hooks(HMODULE target_mod = nullptr) {
    // Reset discovery outputs so re-entry or failed scans never retain stale addresses
    g_wolf_parse_fn = 0;
    g_wolf_parse_str_off = 0x20;
    g_wolf_strdraw_fn = 0;
    g_wolf_reset_text_fn = 0;
    g_wolf_reset_has_disp_fields = false;
    g_wolf_str_assign_cstr = 0;
    g_wolf_str_assign_takes_len = false;
    g_wolf_charcode_addr = 0;
    g_common_events_addr = 0;
    g_data_prefix_addr = 0;
    g_dx_fileread_open = nullptr;
    g_dx_fileread_size = nullptr;
    g_dx_fileread_read = nullptr;
    g_dx_fileread_close = nullptr;
    g_dx_fileread_ltcg = false;
    g_wolf_hooks_diag_msg.clear();

    HMODULE mod = target_mod ? target_mod : GetModuleHandleW(nullptr);
    if (!mod) return false;
    auto base = reinterpret_cast<const uint8_t*>(mod);
    auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return false;
    if (dos->e_lfanew < static_cast<LONG>(sizeof(IMAGE_DOS_HEADER)) || dos->e_lfanew > 0x10000) return false;
    auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return false;
    uint32_t img_size = nt->OptionalHeader.SizeOfImage;
    if (img_size < static_cast<uint32_t>(dos->e_lfanew) + sizeof(IMAGE_NT_HEADERS)) return false;
    auto* secs = IMAGE_FIRST_SECTION(nt);

    const uint8_t* text_ptr = nullptr;
    size_t text_len = 0;
    const uint8_t* rdata_ptr = nullptr;
    size_t rdata_len = 0;
    uintptr_t mod_start = reinterpret_cast<uintptr_t>(base);
    uintptr_t mod_end = mod_start + img_size;

    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        char nm[9]{};
        std::memcpy(nm, secs[i].Name, 8);
        uint32_t sec_va = secs[i].VirtualAddress;
        uint32_t sec_vs = secs[i].Misc.VirtualSize ? secs[i].Misc.VirtualSize : secs[i].SizeOfRawData;
        if (sec_va >= img_size || sec_vs == 0) continue;
        if (sec_vs > img_size - sec_va) sec_vs = img_size - sec_va;
        if (std::strcmp(nm, ".text") == 0) {
            text_ptr = base + sec_va;
            text_len = sec_vs;
        } else if (std::strcmp(nm, ".rdata") == 0) {
            rdata_ptr = base + sec_va;
            rdata_len = sec_vs;
        }
    }
    if (!text_ptr || text_len < 64 || !rdata_ptr || rdata_len < 64) return false;
    uintptr_t t_va = reinterpret_cast<uintptr_t>(text_ptr);
    uintptr_t t_end = t_va + text_len;
    uintptr_t r_va = reinterpret_cast<uintptr_t>(rdata_ptr);
    uintptr_t r_end = r_va + rdata_len;

    auto rel32_dest = [](uintptr_t next_ip, int32_t rel) -> uintptr_t {
        return static_cast<uintptr_t>(static_cast<uint32_t>(next_ip) + static_cast<uint32_t>(rel));
    };

    // Single O(N) pass to index all E8 call targets in .text for O(log N) caller lookups
    std::vector<std::pair<uintptr_t, uintptr_t>> call_index;
    call_index.reserve(text_len / 24);
    for (size_t i = 0; i + 5 <= text_len; ++i) {
        if (text_ptr[i] == 0xE8) {
            int32_t rel = 0;
            std::memcpy(&rel, text_ptr + i + 1, 4);
            uintptr_t call_va = t_va + i;
            uintptr_t dest = rel32_dest(call_va + 5, rel);
            if (dest >= t_va && dest < t_end) {
                call_index.emplace_back(dest, call_va);
            }
        }
    }
    std::sort(call_index.begin(), call_index.end(),
              [](const std::pair<uintptr_t, uintptr_t>& a, const std::pair<uintptr_t, uintptr_t>& b) {
                  return a.first < b.first;
              });

    auto has_callers = [&](uintptr_t fn_va) -> bool {
        auto it = std::lower_bound(call_index.begin(), call_index.end(), fn_va,
                                   [](const std::pair<uintptr_t, uintptr_t>& e, uintptr_t v) { return e.first < v; });
        return it != call_index.end() && it->first == fn_va;
    };

    auto find_callers = [&](uintptr_t fn_va) -> std::vector<uintptr_t> {
        std::vector<uintptr_t> res;
        auto it = std::lower_bound(call_index.begin(), call_index.end(), fn_va,
                                   [](const std::pair<uintptr_t, uintptr_t>& e, uintptr_t v) { return e.first < v; });
        while (it != call_index.end() && it->first == fn_va) {
            res.push_back(it->second);
            ++it;
        }
        return res;
    };

    auto is_prologue_byte = [](uint8_t b) -> bool {
        switch (b) {
            case 0x55: case 0x53: case 0x56: case 0x57: case 0x51:
            case 0x83: case 0x81: case 0x6A: case 0xA1: case 0x8B:
            case 0x33: case 0x66: case 0xE8: case 0xE9: case 0xB8:
            case 0xB9: case 0x80: case 0xF3: case 0x0F: case 0xC7:
                return true;
            default:
                return false;
        }
    };

    auto find_func_start = [&](uintptr_t va) -> uintptr_t {
        if (va <= t_va + 3 || va >= t_end) return 0;
        uintptr_t min_p = (va > t_va + 0x10000u) ? (va - 0x10000u) : t_va;
        // Pass 1: 16-byte aligned boundary preceded by padding/ret AND targeted by >=1 E8 call
        for (uintptr_t p = va & ~static_cast<uintptr_t>(0xFu); p >= min_p; ) {
            if (p <= va) {
                uint8_t cur = *reinterpret_cast<const uint8_t*>(p);
                if (cur != 0xCC && is_prologue_byte(cur)) {
                    bool is_pad = (p == t_va);
                    if (!is_pad) {
                        uint8_t prev1 = *reinterpret_cast<const uint8_t*>(p - 1);
                        uint8_t prev3 = (p >= t_va + 3) ? *reinterpret_cast<const uint8_t*>(p - 3) : 0;
                        is_pad = (prev1 == 0xCC) || (prev1 == 0xC3) || (prev1 == 0x90) ||
                                 (prev3 == 0xC2 && prev1 == 0x00);
                    }
                    if (is_pad && has_callers(p)) {
                        return p;
                    }
                }
            }
            if (p < min_p + 0x10u) break;
            p -= 0x10u;
        }
        // Pass 2: non-aligned boundary preceded by 0xCC AND targeted by >=1 E8 call
        for (uintptr_t p = va; p > min_p; --p) {
            uint8_t prev1 = *reinterpret_cast<const uint8_t*>(p - 1);
            uint8_t cur = *reinterpret_cast<const uint8_t*>(p);
            if (prev1 == 0xCC && cur != 0xCC && is_prologue_byte(cur) && has_callers(p)) {
                return p;
            }
        }
        // Pass 3: 16-byte aligned boundary preceded by 0xCC (e.g. virtual method with no direct E8 caller)
        for (uintptr_t p = va & ~static_cast<uintptr_t>(0xFu); p >= min_p; ) {
            if (p <= va && p > t_va) {
                uint8_t prev1 = *reinterpret_cast<const uint8_t*>(p - 1);
                uint8_t cur = *reinterpret_cast<const uint8_t*>(p);
                if (prev1 == 0xCC && cur != 0xCC && is_prologue_byte(cur)) {
                    return p;
                }
            }
            if (p < min_p + 0x10u) break;
            p -= 0x10u;
        }
        return 0;
    };

    auto has_strdraw_offsets = [&](uintptr_t fn_va) -> bool {
        if (!fn_va || fn_va < t_va || t_end - fn_va < 0x80) return false;
        const uint8_t* dp = reinterpret_cast<const uint8_t*>(fn_va);
        size_t lim = (std::min)(static_cast<size_t>(0x100), static_cast<size_t>(t_end - fn_va));
        bool has18 = false, has30 = false;
        for (size_t k = 0; k + 3 <= lim; ++k) {
            if (dp[k] == 0x8D && (dp[k + 1] & 0xC0u) == 0x40u && (dp[k + 1] & 0x07u) != 4u) {
                if (dp[k + 2] == 0x18) has18 = true;
                if (dp[k + 2] == 0x30) has30 = true;
            }
        }
        return has18 && has30;
    };

    // 1. Discover WolfParseSpecialChars, std::string::assign, and CStrDraw::Draw via 01 06 0C 00
    const uint8_t pat_01060c[4] = { 0x01, 0x06, 0x0C, 0x00 };
    std::unordered_set<uintptr_t> seen_fns;
    std::vector<uintptr_t> strdraw_self_fallback;
    for (size_t ri = 0; ri + 4 <= rdata_len; ++ri) {
        if (std::memcmp(rdata_ptr + ri, pat_01060c, 4) != 0) continue;
        uint32_t str_va = static_cast<uint32_t>(r_va + ri);
        for (size_t ti = 0; ti + 4 <= text_len; ++ti) {
            if (std::memcmp(text_ptr + ti, &str_va, 4) != 0) continue;
            uintptr_t fn = find_func_start(t_va + ti);
            if (!fn || !seen_fns.insert(fn).second) continue;
            auto callers = find_callers(fn);
            const uint8_t* fp = reinterpret_cast<const uint8_t*>(fn);
            size_t fn_avail = t_end - fn;

            if (g_wolf_parse_fn == 0 && callers.size() >= 10 && fn_avail >= 0xC0) {
                bool matched_parse = false;
                size_t scan_lim = (std::min)(static_cast<size_t>(0xE0), fn_avail);
                for (size_t k = 0; k + 11 <= scan_lim; ++k) {
                    if (fp[k] == 0x8D && fp[k + 1] == 0x4D && fp[k + 2] >= 0x08 && fp[k + 2] <= 0x60 &&
                        fp[k + 3] == 0xE8 && fp[k + 8] == 0x80 && fp[k + 9] == 0x38 && fp[k + 10] == 0x40) {
                        uint8_t xx = fp[k + 2];
                        g_wolf_parse_fn = fn;
                        g_wolf_parse_str_off = static_cast<uint32_t>(xx) - 4;
                        matched_parse = true;
                        for (size_t m = k + 11; m + 13 <= k + 0x50 && m + 13 <= fn_avail; ++m) {
                            if (fp[m] == 0x68 && fp[m + 5] == 0x8D && fp[m + 6] == 0x4D &&
                                fp[m + 7] == xx && fp[m + 8] == 0xE8) {
                                uint32_t pushed = 0;
                                std::memcpy(&pushed, fp + m + 1, 4);
                                if (pushed >= r_va && pushed < r_end &&
                                    *reinterpret_cast<const uint8_t*>(static_cast<uintptr_t>(pushed)) == 0) {
                                    int32_t rel = 0;
                                    std::memcpy(&rel, fp + m + 9, 4);
                                    uintptr_t assign_va = rel32_dest(fn + m + 13, rel);
                                    if (assign_va >= t_va && assign_va < t_end) {
                                        g_wolf_str_assign_cstr = assign_va;
                                        bool push0_before = (m >= 2 && fp[m - 2] == 0x6A && fp[m - 1] == 0x00);
                                        bool callee_ret8 = false, callee_ret4 = false;
                                        const uint8_t* ap = reinterpret_cast<const uint8_t*>(assign_va);
                                        size_t a_lim = (std::min)(static_cast<size_t>(0x140), static_cast<size_t>(t_end - assign_va));
                                        for (size_t q = 1; q + 3 <= a_lim; ++q) {
                                            if (ap[q] == 0xCC && ap[q + 1] == 0xCC) break;
                                            bool epilogue_prev = ((ap[q - 1] >= 0x58 && ap[q - 1] <= 0x5F) || ap[q - 1] == 0xC9);
                                            if (epilogue_prev && ap[q] == 0xC2 && ap[q + 2] == 0x00) {
                                                if (ap[q + 1] == 0x08) { callee_ret8 = true; break; }
                                                if (ap[q + 1] == 0x04) { callee_ret4 = true; break; }
                                            }
                                        }
                                        g_wolf_str_assign_takes_len = callee_ret8 ? true : (callee_ret4 ? false : push0_before);
                                        break;
                                    }
                                }
                            }
                        }
                        break;
                    }
                }
                if (matched_parse) continue;
            }
            if (g_wolf_strdraw_fn == 0 && callers.size() >= 1 && callers.size() <= 4) {
                for (uintptr_t cva : callers) {
                    uintptr_t dfn = find_func_start(cva);
                    if (has_strdraw_offsets(dfn)) {
                        g_wolf_strdraw_fn = dfn;
                        const uint8_t* rp = reinterpret_cast<const uint8_t*>(fn);
                        size_t r_lim = (std::min)(static_cast<size_t>(0x100), fn_avail);
                        bool has_cmp88 = false, has_movsd78 = false;
                        for (size_t k = 0; k + 7 <= r_lim; ++k) {
                            if (rp[k] == 0x80 && (rp[k + 1] & 0xC0u) == 0x80u && (rp[k + 1] & 0x07u) != 4u &&
                                rp[k + 2] == 0x88 && rp[k + 3] == 0x00 && rp[k + 4] == 0x00 &&
                                rp[k + 5] == 0x00 && rp[k + 6] == 0x00) {
                                has_cmp88 = true;
                            }
                            if (k + 5 <= r_lim && rp[k] == 0xF2 && rp[k + 1] == 0x0F && rp[k + 2] == 0x11 &&
                                (rp[k + 3] & 0xC0u) == 0x40u && (rp[k + 3] & 0x07u) != 4u && rp[k + 4] == 0x78) {
                                has_movsd78 = true;
                            }
                        }
                        if (has_cmp88 && has_movsd78) {
                            g_wolf_reset_text_fn = fn;
                            g_wolf_reset_has_disp_fields = true;
                        }
                        break;
                    }
                }
            }
            if (g_wolf_strdraw_fn == 0 && fn != g_wolf_parse_fn && has_strdraw_offsets(fn)) {
                strdraw_self_fallback.push_back(fn);
            }
        }
    }
    if (g_wolf_strdraw_fn == 0 && !strdraw_self_fallback.empty()) {
        g_wolf_strdraw_fn = strdraw_self_fallback[0];
    }

    // 2. Discover g_wolf_charcode_addr inside CStrDraw::Draw (GetCharBytes(charcode, p))
    if (g_wolf_strdraw_fn != 0 && t_end - g_wolf_strdraw_fn >= 0x100) {
        const uint8_t* dp = reinterpret_cast<const uint8_t*>(g_wolf_strdraw_fn);
        size_t scan_lim = (std::min)(static_cast<size_t>(0x800), static_cast<size_t>(t_end - g_wolf_strdraw_fn));
        // Primary: universal clamp anchor `cmp eax,1; jge +7; mov eax,1; jmp short` followed by load/push [charcode] + call GetCharBytes
        const uint8_t cc_anchor[11] = { 0x83, 0xF8, 0x01, 0x7D, 0x07, 0xB8, 0x01, 0x00, 0x00, 0x00, 0xEB };
        for (size_t k = 0; k + 32 <= scan_lim && g_wolf_charcode_addr == 0; ++k) {
            if (std::memcmp(dp + k, cc_anchor, sizeof(cc_anchor)) != 0) continue;
            size_t m_end = (std::min)(k + sizeof(cc_anchor) + 32, scan_lim);
            for (size_t m = k + sizeof(cc_anchor); m + 7 <= m_end; ++m) {
                uint32_t va = 0;
                size_t after = 0;
                if (dp[m] == 0xFF && dp[m + 1] == 0x35) {
                    std::memcpy(&va, dp + m + 2, 4);
                    after = m + 6;
                } else if (dp[m] == 0x8B && (dp[m + 1] & 0xC7u) == 0x05u) {
                    std::memcpy(&va, dp + m + 2, 4);
                    after = m + 6;
                } else if (dp[m] == 0xA1) {
                    std::memcpy(&va, dp + m + 1, 4);
                    after = m + 5;
                }
                if (after != 0 && va >= mod_start && va + 4 <= mod_end &&
                    (va < t_va || va >= t_end) && (va < r_va || va >= r_end)) {
                    size_t c_end = (std::min)(after + 8, scan_lim - 5);
                    for (size_t c = after; c <= c_end; ++c) {
                        if (dp[c] == 0xE8) {
                            g_wolf_charcode_addr = static_cast<uintptr_t>(va);
                            break;
                        }
                    }
                    if (g_wolf_charcode_addr != 0) break;
                }
            }
        }
        // Fallback: FF 35 [addr] -> GetCharBytes(charcode, p)
        if (g_wolf_charcode_addr == 0) {
            uintptr_t fallback_cc = 0;
            for (size_t k = 0; k + 14 <= scan_lim; ++k) {
                if (dp[k] == 0xFF && dp[k + 1] == 0x35) {
                    uint32_t va = 0;
                    std::memcpy(&va, dp + k + 2, 4);
                    if (va >= mod_start && va + 4 <= mod_end) {
                        uint32_t val = 0;
                        if (okm::safe_read_u32(static_cast<uintptr_t>(va), val) &&
                            (val == 65001u || val == 932u || val == 936u || val == 949u || val == 950u)) {
                            g_wolf_charcode_addr = static_cast<uintptr_t>(va);
                            break;
                        }
                        if (fallback_cc == 0 && dp[k + 6] == 0xE8 &&
                            dp[k + 11] == 0x83 && dp[k + 12] == 0xC4 && dp[k + 13] == 0x08) {
                            fallback_cc = static_cast<uintptr_t>(va);
                        }
                    }
                }
            }
            if (g_wolf_charcode_addr == 0 && fallback_cc != 0) {
                g_wolf_charcode_addr = fallback_cc;
            }
        }
    }

    // 3. Discover DXLib FileRead_open/size/read/close + CommonEventManager via "BasicData/CommonEvent.dat"
    auto scan_loader_for_fileread = [&](uintptr_t load_fn) -> bool {
        if (load_fn < t_va || load_fn + 0x200 > t_va + text_len) return false;
        const uint8_t* lp = reinterpret_cast<const uint8_t*>(load_fn);
        uintptr_t fn_open = 0, fn_size = 0, fn_read = 0, fn_close = 0;
        size_t pos_open = 0, pos_size = 0, pos_read = 0;

        for (size_t m = 0; m + 20 < 0x1A0 && !fn_open; ++m) {
            if (lp[m] == 0x6A && lp[m + 1] == 0x00) {
                for (size_t j = m + 2; j < m + 22 && j + 6 < 0x1A0; ++j) {
                    if (lp[j] >= 0x50 && lp[j] <= 0x57 && lp[j + 1] == 0xE8) {
                        int32_t rel = 0;
                        std::memcpy(&rel, lp + j + 2, 4);
                        uintptr_t cand = rel32_dest(load_fn + j + 6, rel);
                        if (cand < t_va || cand >= t_va + text_len) continue;
                        for (size_t q = j + 6; q + 1 < j + 18 && q + 1 < 0x1B0; ++q) {
                            if (lp[q] == 0x85) {
                                fn_open = cand;
                                pos_open = j + 6;
                                break;
                            }
                        }
                        if (fn_open) break;
                    }
                }
            }
        }
        if (!fn_open) return false;
        for (size_t m = pos_open; m + 9 < (std::min)(pos_open + 0x90, size_t(0x1B0)); ++m) {
            if (lp[m] >= 0x50 && lp[m] <= 0x57 && lp[m + 1] == 0xE8 &&
                lp[m + 6] == 0x83 && lp[m + 7] == 0xC4 && lp[m + 8] == 0x04) {
                int32_t rel = 0;
                std::memcpy(&rel, lp + m + 2, 4);
                uintptr_t cand = rel32_dest(load_fn + m + 6, rel);
                if (cand >= t_va && cand < t_va + text_len && cand != fn_open) {
                    fn_size = cand;
                    pos_size = m + 9;
                    break;
                }
            }
        }
        if (!fn_size) return false;
        for (size_t m = pos_size; m + 11 < (std::min)(pos_size + 0xA0, size_t(0x1F0)); ++m) {
            if (lp[m] >= 0x50 && lp[m] <= 0x57 &&
                lp[m + 1] >= 0x50 && lp[m + 1] <= 0x57 &&
                lp[m + 2] >= 0x50 && lp[m + 2] <= 0x57 &&
                lp[m + 3] == 0xE8 && lp[m + 8] == 0x83 && lp[m + 9] == 0xC4 && lp[m + 10] == 0x0C) {
                int32_t rel = 0;
                std::memcpy(&rel, lp + m + 4, 4);
                uintptr_t cand = rel32_dest(load_fn + m + 8, rel);
                if (cand >= t_va && cand < t_va + text_len && cand != fn_open && cand != fn_size) {
                    fn_read = cand;
                    pos_read = m + 11;
                    break;
                }
            }
        }
        if (!fn_read) return false;
        for (size_t m = pos_read; m + 6 < (std::min)(pos_read + 0x16, size_t(0x200)); ++m) {
            if (lp[m] >= 0x50 && lp[m] <= 0x57 && lp[m + 1] == 0xE8) {
                int32_t rel = 0;
                std::memcpy(&rel, lp + m + 2, 4);
                uintptr_t cand = rel32_dest(load_fn + m + 6, rel);
                if (cand >= t_va && cand < t_va + text_len && cand != fn_read) {
                    fn_close = cand;
                    break;
                }
            }
        }
        if (!fn_close) return false;

        // Also locate g_data_prefix_addr ("Data/") in loader prologue
        for (size_t m = 0; m + 5 < pos_open; ++m) {
            if (lp[m] == 0xB9) {
                uint32_t imm = 0;
                std::memcpy(&imm, lp + m + 1, 4);
                if (imm >= mod_start && imm < mod_end) {
                    std::string s;
                    if (read_msvc_string_raw(static_cast<uintptr_t>(imm), s) &&
                        (s == "Data/" || s == "Data\\" || s == "data/")) {
                        g_data_prefix_addr = static_cast<uintptr_t>(imm);
                        break;
                    }
                }
            }
        }

        g_dx_fileread_open = reinterpret_cast<DxFileReadOpen_t>(fn_open);
        g_dx_fileread_size = reinterpret_cast<DxFileReadSize_t>(fn_size);
        g_dx_fileread_read = reinterpret_cast<DxFileReadRead_t>(fn_read);
        g_dx_fileread_close = reinterpret_cast<DxFileReadClose_t>(fn_close);
        return true;
    };

    const char* ce_needle = "BasicData/CommonEvent.dat";
    const size_t ce_len = std::strlen(ce_needle) + 1;
    for (size_t ri = 0; ri + ce_len <= rdata_len && !g_dx_fileread_open; ++ri) {
        if (std::memcmp(rdata_ptr + ri, ce_needle, ce_len) != 0) continue;
        uint32_t ce_va = static_cast<uint32_t>(r_va + ri);
        uint8_t push_ce[5] = { 0x68 };
        std::memcpy(push_ce + 1, &ce_va, 4);
        for (size_t ti = 0; ti + 56 <= text_len && !g_dx_fileread_open; ++ti) {
            if (std::memcmp(text_ptr + ti, push_ce, 5) != 0) continue;
            for (size_t k = 5; k + 10 <= 52; ++k) {
                if (text_ptr[ti + k] == 0xB9 && text_ptr[ti + k + 5] == 0xE8) {
                    uint32_t ce_mgr = 0;
                    int32_t rel = 0;
                    std::memcpy(&ce_mgr, text_ptr + ti + k + 1, 4);
                    std::memcpy(&rel, text_ptr + ti + k + 6, 4);
                    uintptr_t load_fn = rel32_dest(t_va + ti + k + 10, rel);
                    if (scan_loader_for_fileread(load_fn)) {
                        g_common_events_addr = static_cast<uintptr_t>(ce_mgr);
                        break;
                    }
                }
            }
        }
    }

    // Fallback for FileRead_*: search "BasicData/TileSetData.dat" (__cdecl)
    if (!g_dx_fileread_open) {
        const char* ts_needle = "BasicData/TileSetData.dat";
        const size_t ts_len = std::strlen(ts_needle) + 1;
        for (size_t ri = 0; ri + ts_len <= rdata_len && !g_dx_fileread_open; ++ri) {
            if (std::memcmp(rdata_ptr + ri, ts_needle, ts_len) != 0) continue;
            uint32_t ts_va = static_cast<uint32_t>(r_va + ri);
            uint8_t push_ts[5] = { 0x68 };
            std::memcpy(push_ts + 1, &ts_va, 4);
            for (size_t ti = 0; ti + 5 <= text_len && !g_dx_fileread_open; ++ti) {
                if (std::memcmp(text_ptr + ti, push_ts, 5) != 0) continue;
                uintptr_t fn = find_func_start(t_va + ti);
                if (fn) scan_loader_for_fileread(fn);
            }
        }
    }

    // Fallback for LTCG (/GL) DXLib FileRead_* (WOLF 3.3x Pro & 3.50):
    // Anchor on FileRead_close(ecx=handle): 51 6A 00 E8 [GetASyncLoadFlag] 8B D0 E8 [close_int] 83 C4 04 59 C3
    if (!g_dx_fileread_open) {
        for (size_t i = 0; i + 20 <= text_len && !g_dx_fileread_open; ++i) {
            if (text_ptr[i] == 0x51 && text_ptr[i + 1] == 0x6A && text_ptr[i + 2] == 0x00 &&
                text_ptr[i + 3] == 0xE8 && text_ptr[i + 8] == 0x8B && text_ptr[i + 9] == 0xD0 &&
                text_ptr[i + 10] == 0xE8 && text_ptr[i + 15] == 0x83 && text_ptr[i + 16] == 0xC4 &&
                text_ptr[i + 17] == 0x04 && text_ptr[i + 18] == 0x59 && text_ptr[i + 19] == 0xC3) {
                uintptr_t fn_close = t_va + i;
                int32_t rel_async = 0, rel_close_int = 0;
                std::memcpy(&rel_async, text_ptr + i + 4, 4);
                std::memcpy(&rel_close_int, text_ptr + i + 11, 4);
                uintptr_t async_fn = rel32_dest(fn_close + 8, rel_async);
                uintptr_t close_int = rel32_dest(fn_close + 15, rel_close_int);
                if (async_fn < t_va || async_fn >= t_end || close_int < t_va || close_int >= t_end) continue;

                // Locate LTCG FileRead_read in [fn_close + 0x10 .. fn_close + 0x800] calling async_fn
                uintptr_t fn_read = 0;
                size_t r_end_off = (std::min)(text_len, i + 0x800);
                for (size_t j = i + 0x10; j + 22 <= r_end_off && !fn_read; ++j) {
                    if (j + 27 <= r_end_off &&
                        text_ptr[j] == 0x55 && text_ptr[j + 1] == 0x8B && text_ptr[j + 2] == 0xEC &&
                        text_ptr[j + 3] == 0x51 && text_ptr[j + 4] == 0xE8 &&
                        text_ptr[j + 9] == 0x50 && text_ptr[j + 10] == 0x52 &&
                        text_ptr[j + 11] == 0x8B && text_ptr[j + 12] == 0xD1 &&
                        text_ptr[j + 13] == 0x8B && text_ptr[j + 14] == 0x4D && text_ptr[j + 15] == 0x08 &&
                        text_ptr[j + 16] == 0xE8 &&
                        text_ptr[j + 21] == 0x83 && text_ptr[j + 22] == 0xC4 && text_ptr[j + 23] == 0x08 &&
                        text_ptr[j + 24] == 0x59 && text_ptr[j + 25] == 0x5D && text_ptr[j + 26] == 0xC3) {
                        int32_t ra = 0;
                        std::memcpy(&ra, text_ptr + j + 5, 4);
                        if (rel32_dest(t_va + j + 9, ra) == async_fn) {
                            fn_read = t_va + j;
                        }
                    } else if (text_ptr[j] == 0xE8 &&
                        text_ptr[j + 5] == 0x50 && text_ptr[j + 6] == 0x52 &&
                        text_ptr[j + 7] == 0x8B && text_ptr[j + 8] == 0xD1 &&
                        text_ptr[j + 9] == 0x8B && text_ptr[j + 10] == 0x4C &&
                        text_ptr[j + 11] == 0x24 && text_ptr[j + 12] == 0x0C &&
                        text_ptr[j + 13] == 0xE8 &&
                        text_ptr[j + 18] == 0x83 && text_ptr[j + 19] == 0xC4 &&
                        text_ptr[j + 20] == 0x08 && text_ptr[j + 21] == 0xC3) {
                        int32_t ra = 0;
                        std::memcpy(&ra, text_ptr + j + 1, 4);
                        if (rel32_dest(t_va + j + 5, ra) == async_fn) {
                            fn_read = t_va + j;
                        }
                    }
                }
                if (!fn_read) continue;

                // Locate LTCG FileRead_open (calls async_fn) and FileRead_size (does not call async_fn)
                // in [fn_close - 0x800 .. fn_close]; both allocate 0x4xx stack and check DXLib charset init.
                size_t scan_start = (i > 0x800) ? (i - 0x800) : 0;
                uintptr_t fn_open = 0, fn_size = 0;
                std::unordered_set<uintptr_t> seen_io;
                for (size_t j = scan_start; j + 0x80 <= i; ++j) {
                    if (text_ptr[j] == 0x81 && text_ptr[j + 1] == 0xEC &&
                        text_ptr[j + 2] >= 0x10 && text_ptr[j + 2] <= 0x30 &&
                        text_ptr[j + 3] == 0x04 && text_ptr[j + 4] == 0x00 && text_ptr[j + 5] == 0x00) {
                        uintptr_t fn = (j > 0 && text_ptr[j - 1] == 0xCC) ? (t_va + j) : find_func_start(t_va + j);
                        if (!fn || fn < t_va + scan_start || fn >= fn_close || !seen_io.insert(fn).second) continue;
                        const uint8_t* fp = reinterpret_cast<const uint8_t*>(fn);
                        size_t avail = fn_close - fn;
                        if (avail < 0x80) continue;
                        bool has_init_check = false;
                        for (size_t k = 0; k + 11 <= 0x80; ++k) {
                            if (fp[k] == 0x8B && (fp[k + 1] & 0xC7u) == 0x05u) {
                                uint8_t reg = (fp[k + 1] >> 3) & 0x07u;
                                uint8_t test_modrm = static_cast<uint8_t>(0xC0u | (reg << 3) | reg);
                                if (fp[k + 6] == 0x85 && fp[k + 7] == test_modrm &&
                                    fp[k + 8] == 0x75 && fp[k + 10] == 0xE8) {
                                    has_init_check = true;
                                    break;
                                }
                            } else if (fp[k] == 0xA1 && fp[k + 5] == 0x85 && fp[k + 6] == 0xC0 &&
                                       fp[k + 7] == 0x75 && fp[k + 9] == 0xE8) {
                                has_init_check = true;
                                break;
                            }
                        }
                        if (!has_init_check) continue;
                        bool calls_async = false;
                        size_t async_lim = (std::min)(static_cast<size_t>(0x180), avail);
                        for (size_t k = 0; k + 5 <= async_lim; ++k) {
                            if (fp[k] == 0xE8) {
                                int32_t r = 0;
                                std::memcpy(&r, fp + k + 1, 4);
                                if (rel32_dest(fn + k + 5, r) == async_fn) {
                                    calls_async = true;
                                    break;
                                }
                            }
                        }
                        if (calls_async && fn_open == 0) fn_open = fn;
                        else if (!calls_async && fn_size == 0) fn_size = fn;
                    }
                }
                if (fn_open != 0 && fn_size != 0) {
                    g_dx_fileread_open = reinterpret_cast<DxFileReadOpen_t>(fn_open);
                    g_dx_fileread_size = reinterpret_cast<DxFileReadSize_t>(fn_size);
                    g_dx_fileread_read = reinterpret_cast<DxFileReadRead_t>(fn_read);
                    g_dx_fileread_close = reinterpret_cast<DxFileReadClose_t>(fn_close);
                    g_dx_fileread_ltcg = true;
                }
            }
        }
    }

    // Fallback for g_data_prefix_addr ("Data/" global std::string static initializer in LTCG WOLF 3.3x/3.50):
    // Pattern: 6A 05 68 [va("Data/")] 68 [dst] E8 ... C6 05 [dst+5] 00
    if (g_data_prefix_addr == 0) {
        const char* dp_needle = "Data/";
        for (size_t ri = 0; ri + 6 <= rdata_len && g_data_prefix_addr == 0; ++ri) {
            if (ri > 0 && rdata_ptr[ri - 1] != 0) continue;
            if (std::memcmp(rdata_ptr + ri, dp_needle, 6) != 0) continue;
            uint32_t dp_va = static_cast<uint32_t>(r_va + ri);
            uint8_t pat[7] = { 0x6A, 0x05, 0x68 };
            std::memcpy(pat + 3, &dp_va, 4);
            for (size_t ti = 0; ti + 24 <= text_len && g_data_prefix_addr == 0; ++ti) {
                if (std::memcmp(text_ptr + ti, pat, 7) != 0) continue;
                if (text_ptr[ti + 7] == 0x68 && text_ptr[ti + 12] == 0xE8) {
                    uint32_t dst = 0;
                    std::memcpy(&dst, text_ptr + ti + 8, 4);
                    if (dst >= mod_start && dst + 24 <= mod_end &&
                        (dst < t_va || dst >= t_end) && (dst < r_va || dst >= r_end)) {
                        uint32_t nul_dst = dst + 5;
                        size_t nul_lim = (std::min)(text_len, ti + 40);
                        for (size_t k = ti + 17; k + 7 <= nul_lim; ++k) {
                            if (text_ptr[k] == 0xC6 && text_ptr[k + 1] == 0x05 && text_ptr[k + 6] == 0x00) {
                                uint32_t wdst = 0;
                                std::memcpy(&wdst, text_ptr + k + 2, 4);
                                if (wdst == nul_dst) {
                                    g_data_prefix_addr = static_cast<uintptr_t>(dst);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    g_wolf_hooks_diag_msg =
        "WOLF hooks: parse=" + hex_ptr(g_wolf_parse_fn) +
        "(off=" + hex_u32(g_wolf_parse_str_off) + ")" +
        " strdraw=" + hex_ptr(g_wolf_strdraw_fn) +
        " resetText=" + hex_ptr(g_wolf_reset_text_fn) +
        (g_wolf_reset_has_disp_fields ? "(disp)" : "") +
        " assign=" + hex_ptr(g_wolf_str_assign_cstr) +
        (g_wolf_str_assign_takes_len ? "(len)" : "(cstr)") +
        " charcode=" + hex_ptr(g_wolf_charcode_addr) +
        " dataPrefix=" + hex_ptr(g_data_prefix_addr) +
        " fileRead=" + hex_ptr(reinterpret_cast<uintptr_t>(g_dx_fileread_open)) +
        "/" + hex_ptr(reinterpret_cast<uintptr_t>(g_dx_fileread_size)) +
        "/" + hex_ptr(reinterpret_cast<uintptr_t>(g_dx_fileread_read)) +
        "/" + hex_ptr(reinterpret_cast<uintptr_t>(g_dx_fileread_close)) +
        (g_dx_fileread_ltcg ? "(ltcg)" : "(cdecl)");
    okm::write_early_hook_log("wolf", g_wolf_hooks_diag_msg);
    return (g_wolf_parse_fn != 0 || g_wolf_strdraw_fn != 0 || g_dx_fileread_open != nullptr);
}

void __stdcall wolf_intercept_draw_string_w(uintptr_t* entry_esp) {
    if (!entry_esp) return;
    TlsGuard guard(g_tls_in_dx);
    if (!guard.entered) return;

    if (!g_dx_stack_calibrated.load(std::memory_order_acquire)) {
        try_calibrate_dx_stack(entry_esp);
        return;
    }
    if (!g_trans_enabled.load()) return;

    uint32_t str_va = 0, slen_u = 0;
    if (!okm::safe_read_u32(reinterpret_cast<uintptr_t>(entry_esp) + g_dx_str_off, str_va)) return;
    if (!okm::safe_read_u32(reinterpret_cast<uintptr_t>(entry_esp) + g_dx_len_off, slen_u)) return;
    if (str_va < 0x10000) return;

    bool is_neg1 = (slen_u == 0xFFFFFFFFu);
    uint32_t read_len = is_neg1 ? 512u : slen_u;
    if (read_len == 0 || read_len > 4096) return;

    std::wstring raw_w(read_len, L'\0');
    if (!okm::safe_read_bytes(static_cast<uintptr_t>(str_va), raw_w.data(), read_len * sizeof(wchar_t))) return;
    size_t nul_pos = raw_w.find(L'\0');
    if (nul_pos != std::wstring::npos) raw_w.resize(nul_pos);
    if (raw_w.size() <= 1 || wolf_is_single_junk_w(raw_w)) return;

    std::wstring tr_w;
    bool hit = false;
    bool already_output = false;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        if (g_trans_outputs_w.count(raw_w) > 0) {
            already_output = true;
        } else {
            auto it = g_trans_dict_w.find(raw_w);
            if (it != g_trans_dict_w.end() && !it->second.empty()) {
                tr_w = it->second;
                hit = true;
            } else if (raw_w.find(L'\n') != std::wstring::npos) {
                std::wstring joined;
                bool any_line_hit = false;
                bool all_translatable_hit = true;
                size_t ls = 0;
                while (ls <= raw_w.size()) {
                    size_t nl = raw_w.find(L'\n', ls);
                    if (nl == std::wstring::npos) nl = raw_w.size();
                    std::wstring seg = raw_w.substr(ls, nl - ls);
                    auto lit = g_trans_dict_w.find(seg);
                    if (lit != g_trans_dict_w.end() && !lit->second.empty()) {
                        joined += lit->second;
                        any_line_hit = true;
                    } else if (!wolf_is_translatable_candidate(wide_to_utf8(seg))) {
                        joined += seg;
                    } else {
                        all_translatable_hit = false;
                        break;
                    }
                    if (nl < raw_w.size()) joined.push_back(L'\n');
                    if (nl == raw_w.size()) break;
                    ls = nl + 1;
                }
                if (any_line_hit && all_translatable_hit) {
                    tr_w = std::move(joined);
                    hit = true;
                }
            }
        }
    }

    if (hit) {
        const wchar_t* tr_ptr = nullptr;
        size_t tr_len = 0;
        {
            std::lock_guard<std::mutex> blk(g_dx_tr_ring_mu);
            std::wstring& slot = g_dx_tr_ring[g_dx_tr_ring_idx++ & 7u];
            slot = std::move(tr_w);
            tr_ptr = slot.c_str();
            tr_len = slot.size();
        }
        entry_esp[g_dx_str_off / 4] = reinterpret_cast<uintptr_t>(tr_ptr);
        if (!is_neg1) {
            entry_esp[g_dx_len_off / 4] = static_cast<uintptr_t>(tr_len);
        }
        g_trans_hits.fetch_add(1, std::memory_order_relaxed);
    } else if (!already_output) {
        g_trans_misses.fetch_add(1, std::memory_order_relaxed);
        wolf_queue_capture(wide_to_utf8(raw_w), "wolf.draw");
    }
    uint32_t dc = g_dx_diag_count.fetch_add(1, std::memory_order_relaxed);
    if (dc < 15) {
        std::string u8 = wide_to_utf8(raw_w);
        if (u8.size() > 80) u8.resize(80);
        okm::write_early_hook_log(
            "wolf",
            "dx_draw[" + std::to_string(dc) + "] len=" + std::to_string(raw_w.size()) +
            (hit ? " HIT" : (already_output ? " OUT" : " MISS")) + " text=" + u8
        );
    }
}

__declspec(naked) void hook_dxlib_draw_string_w_naked() {
    __asm {
        pushad
        sub esp, 64
        movups [esp], xmm0
        movups [esp+16], xmm1
        movups [esp+32], xmm2
        movups [esp+48], xmm3
        lea eax, [esp + 96]
        push eax
        call wolf_intercept_draw_string_w
        movups xmm0, [esp]
        movups xmm1, [esp+16]
        movups xmm2, [esp+32]
        movups xmm3, [esp+48]
        add esp, 64
        popad
        jmp dword ptr [g_orig_dx_draw_string_w]
    }
}

bool discover_dxlib_draw_string_w() {
    HMODULE mod = GetModuleHandleW(nullptr);
    if (!mod) return false;
    auto base = reinterpret_cast<const uint8_t*>(mod);
    auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return false;
    auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return false;
    auto* secs = IMAGE_FIRST_SECTION(nt);
    const uint8_t* text_ptr = nullptr;
    size_t text_len = 0;
    const uint8_t* rdata_ptr = nullptr;
    size_t rdata_len = 0;
    std::vector<std::pair<const uint8_t*, size_t>> writable_secs;
    for (WORD i = 0; i < nt->FileHeader.NumberOfSections; ++i) {
        char nm[9]{};
        std::memcpy(nm, secs[i].Name, 8);
        if (std::strcmp(nm, ".text") == 0) {
            text_ptr = base + secs[i].VirtualAddress;
            text_len = secs[i].Misc.VirtualSize;
        } else if (std::strcmp(nm, ".rdata") == 0) {
            rdata_ptr = base + secs[i].VirtualAddress;
            rdata_len = secs[i].Misc.VirtualSize;
        } else if (secs[i].Characteristics & IMAGE_SCN_MEM_WRITE) {
            writable_secs.emplace_back(base + secs[i].VirtualAddress, secs[i].Misc.VirtualSize);
        }
    }
    if (!text_ptr || text_len < 64) return false;

    uint32_t glyph_slot = 0;
    HMODULE gdi = GetModuleHandleW(L"gdi32.dll");
    uint32_t ggo_w = gdi ? static_cast<uint32_t>(reinterpret_cast<uintptr_t>(GetProcAddress(gdi, "GetGlyphOutlineW"))) : 0;
    uint32_t ggo_a = gdi ? static_cast<uint32_t>(reinterpret_cast<uintptr_t>(GetProcAddress(gdi, "GetGlyphOutlineA"))) : 0;
    uint32_t to_w = gdi ? static_cast<uint32_t>(reinterpret_cast<uintptr_t>(GetProcAddress(gdi, "TextOutW"))) : 0;
    if (ggo_w != 0) {
        for (int attempt = 0; attempt < 8 && glyph_slot == 0; ++attempt) {
            for (const auto& ws : writable_secs) {
                for (size_t off = 4; off + 12 <= ws.second; off += 4) {
                    uint32_t v = 0;
                    std::memcpy(&v, ws.first + off, 4);
                    if (v != ggo_w) continue;
                    uint32_t v_next = 0, v_next2 = 0, v_prev = 0;
                    std::memcpy(&v_next, ws.first + off + 4, 4);
                    std::memcpy(&v_next2, ws.first + off + 8, 4);
                    std::memcpy(&v_prev, ws.first + off - 4, 4);
                    if ((ggo_a && (v_next == ggo_a || v_prev == ggo_a)) || (to_w && v_next2 == to_w)) {
                        glyph_slot = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(ws.first + off));
                        break;
                    }
                }
                if (glyph_slot != 0) break;
            }
            if (glyph_slot == 0 && attempt < 7) Sleep(150);
        }
    }

    auto find_bytes = [](const uint8_t* hay, size_t hlen, const void* needle, size_t nlen) -> const uint8_t* {
        if (!hay || hlen < nlen) return nullptr;
        for (size_t i = 0; i + nlen <= hlen; ++i) {
            if (std::memcmp(hay + i, needle, nlen) == 0) return hay + i;
        }
        return nullptr;
    };

    if (glyph_slot == 0) {
        const char* target_api = "GetGlyphOutlineW";
        const uint8_t* str_loc = find_bytes(rdata_ptr ? rdata_ptr : text_ptr, rdata_ptr ? rdata_len : text_len, target_api, 17);
        if (str_loc) {
            uint32_t str_va = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(str_loc));
            uint8_t push_pat[5] = { 0x68 };
            std::memcpy(push_pat + 1, &str_va, 4);
            for (size_t i = 0; i + 40 <= text_len && glyph_slot == 0; ++i) {
                if (std::memcmp(text_ptr + i, push_pat, 5) == 0) {
                    bool seen_call = false;
                    for (size_t j = i + 5; j + 6 <= i + 36 && j + 6 <= text_len; ++j) {
                        if ((text_ptr[j] == 0xFF && text_ptr[j + 1] == 0x15) ||
                            (text_ptr[j] == 0xFF && text_ptr[j + 1] >= 0xD0 && text_ptr[j + 1] <= 0xD7)) {
                            seen_call = true;
                        }
                        if (seen_call && text_ptr[j] == 0xA3) {
                            std::memcpy(&glyph_slot, text_ptr + j + 1, 4);
                            break;
                        }
                    }
                }
            }
        }
    }
    if (glyph_slot == 0) {
        okm::write_early_hook_log("wolf", "discover_dxlib: glyph_slot not found");
        return false;
    }

    auto find_func_start = [&](uintptr_t addr) -> uintptr_t {
        uintptr_t tstart = reinterpret_cast<uintptr_t>(text_ptr);
        if (addr <= tstart || addr >= tstart + text_len) return 0;
        for (uintptr_t p = addr; p > tstart + 1; --p) {
            uint8_t prev = *reinterpret_cast<const uint8_t*>(p - 1);
            uint8_t cur = *reinterpret_cast<const uint8_t*>(p);
            if (prev == 0xCC && (cur == 0x55 || cur == 0x53 || cur == 0x56 || cur == 0x83 || cur == 0x81 || cur == 0x6A)) {
                return p;
            }
        }
        return 0;
    };

    auto find_callers = [&](uintptr_t fn_addr) -> std::vector<uintptr_t> {
        std::vector<uintptr_t> res;
        uintptr_t tstart = reinterpret_cast<uintptr_t>(text_ptr);
        for (size_t i = 0; i + 5 <= text_len; ++i) {
            if (text_ptr[i] == 0xE8) {
                int32_t rel = 0;
                std::memcpy(&rel, text_ptr + i + 1, 4);
                uintptr_t call_va = tstart + i;
                uintptr_t dest = static_cast<uintptr_t>(static_cast<int32_t>(call_va + 5) + rel);
                if (dest == fn_addr) res.push_back(call_va);
            }
        }
        return res;
    };

    std::vector<uintptr_t> queue;
    std::unordered_set<uintptr_t> visited;
    for (size_t i = 0; i + 4 <= text_len; ++i) {
        if (std::memcmp(text_ptr + i, &glyph_slot, 4) == 0) {
            uintptr_t fn = find_func_start(reinterpret_cast<uintptr_t>(text_ptr) + i);
            if (fn && visited.insert(fn).second) queue.push_back(fn);
        }
    }

    for (int hop = 0; hop < 7 && !queue.empty(); ++hop) {
        std::vector<uintptr_t> next_q;
        for (uintptr_t fn : queue) {
            const auto* fp = reinterpret_cast<const uint8_t*>(fn);
            auto callers = find_callers(fn);
            if (callers.size() >= 4) {
                std::unordered_map<uint32_t, int> add_esp_counts;
                for (uintptr_t csite : callers) {
                    const auto* cp = reinterpret_cast<const uint8_t*>(csite + 5);
                    for (int off = 0; off <= 12; ++off) {
                        if (cp[off] == 0x83 && cp[off + 1] == 0xC4 && cp[off + 2] >= 0x60 && cp[off + 2] <= 0x7F) {
                            add_esp_counts[cp[off + 2]]++;
                            break;
                        }
                        if (cp[off] == 0x81 && cp[off + 1] == 0xC4) {
                            uint32_t v = 0;
                            std::memcpy(&v, cp + off + 2, 4);
                            if (v >= 0x80 && v <= 0x120) {
                                add_esp_counts[v]++;
                                break;
                            }
                        }
                    }
                }
                for (const auto& kv : add_esp_counts) {
                    if (kv.second >= 4) {
                        g_dx_draw_target = fn;
                        bool static_cal = false;
                        for (size_t p = 0; p + 12 <= 96; ++p) {
                            if (fp[p] == 0x8B && fp[p + 1] == 0x75 && fp[p + 2] >= 0x20 && fp[p + 2] <= 0x80) {
                                uint8_t fm_off = fp[p + 2];
                                for (size_t q = p + 3; q + 7 <= p + 36 && q + 7 <= 128; ++q) {
                                    if (fp[q] == 0x83 && fp[q + 1] == 0xBE &&
                                        fp[q + 2] == 0xA0 && fp[q + 3] == 0xA5 && fp[q + 4] == 0x09 &&
                                        fp[q + 5] == 0x00 && fp[q + 6] == 0x00) {
                                        g_dx_str_off = static_cast<uint32_t>(fm_off) - 0x18;
                                        g_dx_len_off = static_cast<uint32_t>(fm_off) + 0x04;
                                        g_dx_stack_calibrated.store(true, std::memory_order_release);
                                        static_cal = true;
                                        break;
                                    }
                                }
                                if (static_cal) break;
                            }
                        }
                        g_dx_diag_msg =
                            "DXLib WCHAR_T hook: slot=" + hex_u32(glyph_slot) +
                            " fn=" + hex_ptr(fn) +
                            " hop=" + std::to_string(hop) +
                            " cleanup=" + hex_u32(kv.first) +
                            " callers=" + std::to_string(kv.second) +
                            " str_off=" + hex_u32(g_dx_str_off) +
                            " len_off=" + hex_u32(g_dx_len_off) +
                            " staticCal=" + (static_cal ? "1" : "0");
                        okm::write_early_hook_log("wolf", g_dx_diag_msg);
                        return true;
                    }
                }
            }
            for (uintptr_t csite : callers) {
                uintptr_t cfn = find_func_start(csite);
                if (cfn && visited.insert(cfn).second) next_q.push_back(cfn);
            }
        }
        queue = std::move(next_q);
    }
    okm::write_early_hook_log("wolf", "discover_dxlib: no candidate matched in 7 hops (glyph_slot=" + hex_u32(glyph_slot) + ")");
    return false;
}
#endif

void apply_translation_configure(const std::string& p) {
    bool prev_enabled = g_trans_enabled.load();
    if (p.find("\"enabled\":true") != std::string::npos) g_trans_enabled.store(true);
    else if (p.find("\"enabled\":false") != std::string::npos) g_trans_enabled.store(false);
    if (p.find("\"captureUntranslated\":true") != std::string::npos) g_trans_capture.store(true);
    else if (p.find("\"captureUntranslated\":false") != std::string::npos) g_trans_capture.store(false);
    int mc = okm::extract_json_int(p, "maxCaptured", 0);
    if (mc > 100) {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        g_trans_max_captured = static_cast<size_t>(mc);
    }
    bool en = g_trans_enabled.load();
    if (g_jp_locale_active) okm::set_cjk_font_unify(en);
    if (en) {
        apply_wolf_db_translations();
    } else if (prev_enabled) {
        restore_wolf_db_translations();
    }
    sync_wolf_window_title();
}

std::string handle_translation_configure_rpc(const std::string& p) {
    apply_translation_configure(p);
    size_t dict_sz = 0, cap_sz = 0;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        dict_sz = g_trans_dict.size();
        cap_sz = g_trans_captured.size();
    }
    std::ostringstream oss;
    bool any_hook = g_wolf_parse_installed.load() || g_wolf_strdraw_installed.load() || g_dx_hook_installed.load();
    oss << "{\"enabled\":" << (g_trans_enabled.load() ? 1 : 0)
        << ",\"captureUntranslated\":" << (g_trans_capture.load() ? 1 : 0)
        << ",\"dictSize\":" << dict_sz
        << ",\"hitCount\":" << g_trans_hits.load()
        << ",\"missCount\":" << g_trans_misses.load()
        << ",\"capturedCount\":" << cap_sz
        << ",\"hooksInstalled\":" << (any_hook ? 1 : 0) << "}";
    return oss.str();
}

std::string handle_translation_set_entries_rpc(const std::string& p) {
    bool replace = p.find("\"replace\":true") != std::string::npos;
    auto incoming = parse_json_string_map(p, "entries");
    size_t added = 0;
    size_t dict_sz = 0;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        if (replace) {
            g_trans_dict.clear();
            g_trans_dict_w.clear();
            g_trans_outputs_w.clear();
            g_trans_outputs_raw.clear();
            g_trans_output_sigs.clear();
        }
        for (const auto& kv : incoming) {
            std::wstring kw = utf8_to_wide(kv.first);
            std::wstring vw = utf8_to_wide(kv.second);
            if (!kw.empty() && !vw.empty() && !wolf_is_single_junk_w(kw)) {
                g_trans_dict[kv.first] = kv.second;
                g_trans_dict_w[kw] = vw;
                g_trans_outputs_w.insert(vw);
                g_trans_outputs_raw.insert(kv.second);
                std::string stripped = strip_wolf_control_codes_u8(kv.second);
                if (!stripped.empty()) {
                    g_trans_outputs_raw.insert(stripped);
                    std::string sig = wolf_extract_cjk_sig(stripped);
                    if (!sig.empty()) g_trans_output_sigs.insert(std::move(sig));
                }
                ++added;
            }
        }
        dict_sz = g_trans_dict.size();
    }
    if (g_trans_enabled.load()) {
        if (added > 0) apply_wolf_db_translations();
        sync_wolf_window_title();
    }
    std::ostringstream oss;
    oss << "{\"ok\":1,\"added\":" << added << ",\"dictSize\":" << dict_sz << "}";
    return oss.str();
}

std::string handle_translation_poll_captured_rpc(const std::string& p) {
    int lim = okm::extract_json_int(p, "limit", 100);
    if (lim < 1) lim = 1;
    if (lim > 500) lim = 500;
    std::vector<std::pair<std::string, std::string>> batch;
    size_t rem = 0, dict_sz = 0;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        while (!g_trans_captured.empty() && static_cast<int>(batch.size()) < lim) {
            auto item = std::move(g_trans_captured.front());
            g_trans_captured.pop_front();
            g_trans_captured_set.erase(item.first);
            batch.push_back(std::move(item));
        }
        rem = g_trans_captured.size();
        dict_sz = g_trans_dict.size();
    }
    std::ostringstream oss;
    oss << "{\"items\":[";
    for (size_t i = 0; i < batch.size(); ++i) {
        if (i > 0) oss << ",";
        oss << "{\"original\":\"" << json_escape(batch[i].first)
            << "\",\"context\":\"" << json_escape(batch[i].second) << "\"}";
    }
    oss << "],\"remaining\":" << rem
        << ",\"hitCount\":" << g_trans_hits.load()
        << ",\"missCount\":" << g_trans_misses.load()
        << ",\"dictSize\":" << dict_sz << "}";
    return oss.str();
}

template <typename Fn>
void scan_wolf_heap_msvc_strings(Fn&& push_item) {
#if defined(_M_IX86)
    std::vector<std::pair<uintptr_t, uintptr_t>> rw_ranges;
    MEMORY_BASIC_INFORMATION mbi{};
    uintptr_t addr = 0x10000;
    size_t total_bytes = 0;
    constexpr size_t kMaxTotalScan = 384u * 1024u * 1024u;
    while (addr < 0x7FFF0000u && VirtualQuery(reinterpret_cast<LPCVOID>(addr), &mbi, sizeof(mbi)) == sizeof(mbi)) {
        uintptr_t base = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
        size_t rsz = mbi.RegionSize;
        if (mbi.State == MEM_COMMIT && mbi.Type == MEM_PRIVATE &&
            (mbi.Protect & PAGE_READWRITE) && !(mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) &&
            rsz >= 4096 && rsz <= 64u * 1024u * 1024u) {
            if (total_bytes + rsz <= kMaxTotalScan) {
                rw_ranges.emplace_back(base, base + rsz);
                total_bytes += rsz;
            }
        }
        uintptr_t next = base + rsz;
        if (next <= addr) break;
        addr = next;
    }

    auto in_rw = [&](uintptr_t ptr, size_t need) -> bool {
        auto it = std::upper_bound(rw_ranges.begin(), rw_ranges.end(), ptr, [](uintptr_t p, const std::pair<uintptr_t, uintptr_t>& r) {
            return p < r.first;
        });
        if (it == rw_ranges.begin()) return false;
        --it;
        return ptr >= it->first && ptr + need <= it->second;
    };

    auto valid_wolf_ram_str = [&](const std::string& raw, std::string& u8_out) -> bool {
        for (unsigned char c : raw) {
            if (c < 0x20 && c != '\r' && c != '\n' && c != '\t') return false;
        }
        u8_out = wolf_bytes_to_utf8(raw);
        if (u8_out.empty() || is_transient_wolf_title(u8_out)) return false;
        std::wstring w = utf8_to_wide(u8_out);
        if (w.size() <= 1) return false;
        bool has_cjk = false;
        for (wchar_t wc : w) {
            if (wc >= 0x3040 && wc <= 0x9FFF) { has_cjk = true; break; }
            if (wc >= 0xFF01 && wc <= 0xFF9F) { has_cjk = true; break; }
        }
        if (!has_cjk) return false;
        return wolf_is_translatable_candidate(u8_out);
    };

    constexpr size_t kChunk = 65536;
    std::vector<uint8_t> buf(kChunk + 24);
    std::string tmp;
    std::string u8_tmp;
    for (const auto& rg : rw_ranges) {
        uintptr_t pos = rg.first;
        while (pos < rg.second) {
            size_t to_read = (std::min)(kChunk, static_cast<size_t>(rg.second - pos));
            if (to_read < 24) break;
            if (!okm::safe_read_bytes(pos, buf.data(), to_read)) {
                pos += kChunk;
                continue;
            }
            for (size_t off = 0; off + 24 <= to_read; off += 4) {
                uint32_t sz = 0, cap = 0;
                std::memcpy(&sz, buf.data() + off + 16, 4);
                std::memcpy(&cap, buf.data() + off + 20, 4);
                if (sz < 2 || sz > 1500 || sz > cap || cap < 15 || cap > 4095 || (cap & 0x0Fu) != 0x0Fu) {
                    continue;
                }
                if (cap == 15) {
                    if (buf[off + sz] != 0) continue;
                    tmp.assign(reinterpret_cast<const char*>(buf.data() + off), sz);
                } else {
                    uint32_t ptr = 0;
                    std::memcpy(&ptr, buf.data() + off, 4);
                    if (ptr < 0x10000 || !in_rw(ptr, sz + 1)) continue;
                    tmp.resize(sz + 1);
                    if (!okm::safe_read_bytes(static_cast<uintptr_t>(ptr), tmp.data(), sz + 1)) continue;
                    if (tmp[sz] != '\0') continue;
                    tmp.resize(sz);
                }
                if (valid_wolf_ram_str(tmp, u8_tmp)) {
                    push_item(pos + off, u8_tmp, "wolf.ram");
                }
            }
            pos += kChunk;
        }
    }
#else
    (void)push_item;
#endif
}

void apply_wolf_ram_translations() {
    // Only needed as fallback when high-level Parse/StrDraw hooks are unavailable
    if (!g_trans_enabled.load() || g_wolf_parse_installed.load() || g_wolf_strdraw_installed.load()) return;
    std::unordered_map<std::string, std::string> dict_copy;
    {
        std::lock_guard<std::mutex> lk(g_trans_mu);
        dict_copy = g_trans_dict;
    }
    if (dict_copy.empty()) return;
    if (g_ram_str_addrs.empty()) {
        scan_wolf_heap_msvc_strings([&](uintptr_t addr, const std::string& s, const std::string&) {
            auto& vec = g_ram_str_addrs[s];
            if (vec.size() < 32) vec.push_back(addr);
        });
    }
    for (const auto& kv : dict_copy) {
        if (kv.second.empty()) continue;
        auto it = g_ram_str_addrs.find(kv.first);
        if (it == g_ram_str_addrs.end()) continue;
        for (uintptr_t addr : it->second) {
            auto it_saved = g_db_saved_strings.find(addr);
            if (it_saved == g_db_saved_strings.end()) {
                uint8_t hdr[24]{};
                if (!okm::safe_read_bytes(addr, hdr, sizeof(hdr))) continue;
                std::string cur;
                if (!read_msvc_string_utf8(addr, cur) || cur != kv.first) continue;
                SavedMsvcString saved;
                std::memcpy(saved.orig_hdr, hdr, sizeof(hdr));
                saved.orig_utf8 = kv.first;
                saved.use_cp932 = false;
                it_saved = g_db_saved_strings.emplace(addr, std::move(saved)).first;
            }
            std::string cur_u8;
            if (read_msvc_string_utf8(addr, cur_u8) && cur_u8 != kv.second) {
                write_msvc_string_trans(addr, kv.second, it_saved->second.use_cp932);
            }
        }
    }
}

std::string handle_translation_extract_runtime_rpc() {
    std::vector<std::pair<std::string, std::string>> items;
    std::unordered_set<std::string> seen;
    auto push_item = [&](const std::string& s, const std::string& ctx) -> bool {
        if (items.size() >= 80000) return false;
        if (!wolf_is_translatable_candidate(s) || is_transient_wolf_title(s)) return false;
        if (seen.insert(s).second) {
            items.emplace_back(s, ctx);
            return true;
        }
        return false;
    };

    // 1. Collect all DB strings (UserDB, CDataBase, SysDB, StringVars) + discover every .mps map path
    std::vector<std::string> map_paths;
    std::unordered_set<std::string> map_paths_seen;
    auto maybe_record_mps = [&](const std::string& sv) {
        std::string low = to_lower_str(trim_ascii_ws(sv));
        if (low.size() >= 5 && low.compare(low.size() - 4, 4, ".mps") == 0) {
            std::string clean = trim_ascii_ws(sv);
            for (char& ch : clean) if (ch == '\\') ch = '/';
            if (map_paths_seen.insert(low).second) {
                map_paths.push_back(clean);
            }
        }
    };

    for_each_wolf_db_string([&](uintptr_t addr, const std::string& ctx) {
        auto it_s = g_db_saved_strings.find(addr);
        if (it_s != g_db_saved_strings.end()) {
            maybe_record_mps(it_s->second.orig_utf8);
            push_item(it_s->second.orig_utf8, ctx);
            return;
        }
        std::string sv;
        if (read_msvc_string_utf8(addr, sv)) {
            maybe_record_mps(sv);
            push_item(sv, ctx);
        }
    });
    size_t db_count = items.size();

    // Also include any loose .mps files in <gameDir>/Data/MapData
    if (!g_wolf_game_dir_utf8.empty()) {
        std::error_code ec;
        std::filesystem::path mdir = std::filesystem::path(utf8_to_wide(g_wolf_game_dir_utf8)) / L"Data" / L"MapData";
        if (std::filesystem::is_directory(mdir, ec)) {
            for (const auto& ent : std::filesystem::recursive_directory_iterator(mdir, ec)) {
                if (!ent.is_regular_file(ec)) continue;
                std::wstring ext = ent.path().extension().wstring();
                for (auto& c : ext) c = static_cast<wchar_t>(std::towlower(c));
                if (ext == L".mps") {
                    std::wstring rel = std::filesystem::relative(ent.path(), mdir.parent_path(), ec).wstring();
                    if (!rel.empty()) maybe_record_mps(wide_to_utf8(rel));
                }
            }
        }
    }

    // 2. Read decrypted BasicData/CommonEvent.dat, Game.dat, and ALL Map*.mps via GamePro's DXLib FileRead_*
    size_t common_count = 0;
    size_t map_count = 0;
    size_t maps_opened = 0;
    size_t game_dat_count = 0;

    std::string data_prefix = "Data/";
    if (g_data_prefix_addr != 0) {
        std::string dp;
        if (read_msvc_string_raw(g_data_prefix_addr, dp) && !dp.empty()) {
            data_prefix = dp;
        }
    }

    if (g_dx_fileread_open) {
        std::vector<uint8_t> fbuf;
        if (dx_read_wolf_file(data_prefix + "BasicData/CommonEvent.dat", fbuf) ||
            dx_read_wolf_file("BasicData/CommonEvent.dat", fbuf)) {
            common_count = scan_wolf_dat_strings(fbuf.data(), fbuf.size(), false, "wolf.common", push_item);
        }
        if (dx_read_wolf_file(data_prefix + "BasicData/Game.dat", fbuf) ||
            dx_read_wolf_file("BasicData/Game.dat", fbuf)) {
            game_dat_count = scan_wolf_dat_strings(fbuf.data(), fbuf.size(), false, "wolf.game", push_item);
        }
        // If DB RAM scan yielded 0 entries (e.g. non-standard DB layout), also scan .dat files directly
        if (db_count == 0) {
            for (const char* db_rel : { "BasicData/DataBase.dat", "BasicData/CDataBase.dat", "BasicData/SysDataBase.dat" }) {
                if (dx_read_wolf_file(data_prefix + db_rel, fbuf) || dx_read_wolf_file(db_rel, fbuf)) {
                    scan_wolf_dat_strings(fbuf.data(), fbuf.size(), false, "wolf.db.dat", push_item);
                }
            }
        }
        for (const std::string& mp : map_paths) {
            if (items.size() >= 80000) break;
            bool ok = dx_read_wolf_file(data_prefix + mp, fbuf);
            if (!ok && to_lower_str(mp).rfind("mapdata/", 0) != 0) {
                ok = dx_read_wolf_file(data_prefix + "MapData/" + mp, fbuf);
            }
            if (!ok) {
                ok = dx_read_wolf_file(mp, fbuf);
            }
            if (ok && !fbuf.empty()) {
                ++maps_opened;
                map_count += scan_wolf_dat_strings(fbuf.data(), fbuf.size(), true, "wolf.map", push_item);
            }
        }
    }

    // 3. Window title & realtime captured strings
    {
        std::lock_guard<std::mutex> tlk(g_title_mu);
        if (!g_orig_title_utf8.empty()) {
            push_item(g_orig_title_utf8, "wolf.title");
        }
    }
    {
        std::lock_guard<std::mutex> dlk(g_trans_mu);
        for (const auto& kv : g_trans_captured) {
            push_item(kv.first, kv.second);
        }
    }

    // 4. Fallback heap scan ONLY if DXLib FileRead_* was unavailable or yielded no CommonEvent strings
    size_t ram_added = 0;
    if (common_count == 0) {
        g_ram_str_addrs.clear();
        scan_wolf_heap_msvc_strings([&](uintptr_t addr, const std::string& s, const std::string& ctx) {
            auto& vec = g_ram_str_addrs[s];
            if (vec.size() < 32) vec.push_back(addr);
            if (push_item(s, ctx)) ++ram_added;
        });
    }

    // Cap serialized JSON comfortably below okm_protocol::MAX_FRAME_SIZE (16 MB)
    constexpr size_t kMaxJsonBytes = 12u * 1024u * 1024u;
    std::string out_json;
    out_json.reserve((std::min)(items.size() * 96u + 64u, kMaxJsonBytes + 256u));
    out_json += "{\"items\":[";
    size_t emitted = 0;
    for (size_t i = 0; i < items.size(); ++i) {
        std::string piece;
        if (emitted > 0) piece.push_back(',');
        piece += "{\"original\":\"";
        piece += json_escape(items[i].first);
        piece += "\",\"context\":\"";
        piece += json_escape(items[i].second);
        piece += "\"}";
        if (out_json.size() + piece.size() + 16 > kMaxJsonBytes) break;
        out_json += piece;
        ++emitted;
    }
    out_json += "]}";

    std::string ext_msg =
        "extractRuntime: db=" + std::to_string(db_count) +
        " common=" + std::to_string(common_count) +
        " maps=" + std::to_string(map_count) + "(" + std::to_string(maps_opened) + "/" + std::to_string(map_paths.size()) + ")" +
        " game=" + std::to_string(game_dat_count) +
        " ram=" + std::to_string(ram_added) +
        " emitted=" + std::to_string(emitted) + "/" + std::to_string(items.size()) +
        " bytes=" + std::to_string(out_json.size());
    okm::write_early_hook_log("wolf", ext_msg);
    notify_log("info", ext_msg);
    return out_json;
}

DWORD WINAPI bootstrap_thread_proc(LPVOID) {
    DWORD pid = GetCurrentProcessId();
    okm::write_early_hook_log("wolf", "bootstrap_thread started");
    std::string boot_json;
    if (!okm::read_boot_config_retry(pid, boot_json)) {
        okm::write_early_hook_log("wolf", "okm_rt_read_boot_config failed");
        return 0;
    }
    std::string pipe_name = okm::extract_json_string(boot_json, "pipeName");
    std::string runtime_dir = okm::extract_json_string(boot_json, "runtimeDir");
    std::string game_dir = okm::extract_json_string(boot_json, "gameDir");
    g_wolf_game_dir_utf8 = game_dir;
    std::string save_redirect_dir = okm::extract_json_string(boot_json, "saveRedirectDir");
    bool jp_locale = boot_json.find("\"jpLocale\":true") != std::string::npos;
    okm::write_early_hook_log("wolf", "boot config loaded pipe=" + pipe_name + " sigDir=" + runtime_dir);
    if (pipe_name.empty()) {
        okm::write_early_hook_log("wolf", "empty pipeName; aborting");
        return 0;
    }

    std::string jp_summary;
    if (jp_locale) {
        g_jp_locale_active = okm::install_jp_locale_hooks(&jp_summary);
        okm::write_early_hook_log("wolf", jp_summary);
    }

    bool save_hook_ok = false;
    if (!save_redirect_dir.empty()) {
        save_hook_ok = install_save_redirect_hooks(game_dir, save_redirect_dir);
        okm::write_early_hook_log("wolf", std::string("save redirect hooks: ") + (save_hook_ok ? "ok" : "fail") + " -> " + save_redirect_dir);
    }

    scan_wolf_signatures(runtime_dir);
    discover_wolf_dbs_universal();

    // Wait up to 5s for game DB vectors to populate and auto-calibrate strides
    for (int w = 0; w < 20; ++w) {
        if (calibrate_db_layout_from_ram()) break;
        Sleep(250);
    }

#ifndef OKM_WOLF_TRANSLATION_ENABLED
#define OKM_WOLF_TRANSLATION_ENABLED 0
#endif

    g_exe_uses_process_heap = !exe_imports_heap_create();
#if OKM_WOLF_TRANSLATION_ENABLED
    install_wolf_gdi_and_title_hooks();
#if defined(_M_IX86)
    discover_wolf_text_and_fs_hooks();
    if (g_wolf_parse_fn != 0) {
        MH_STATUS cs = MH_CreateHook(
            reinterpret_cast<LPVOID>(g_wolf_parse_fn),
            reinterpret_cast<LPVOID>(&hook_wolf_parse_naked),
            &g_orig_wolf_parse
        );
        MH_STATUS es = (cs == MH_OK) ? MH_EnableHook(reinterpret_cast<LPVOID>(g_wolf_parse_fn)) : cs;
        if (cs == MH_OK && es == MH_OK) {
            g_wolf_parse_installed.store(true);
            okm::write_early_hook_log("wolf", "WolfParseSpecialChars hook installed at " + hex_ptr(g_wolf_parse_fn));
        } else {
            okm::write_early_hook_log("wolf", "WolfParseSpecialChars hook FAILED at " + hex_ptr(g_wolf_parse_fn) +
                                      " create=" + std::to_string(static_cast<int>(cs)) +
                                      " enable=" + std::to_string(static_cast<int>(es)));
        }
    }
    if (g_wolf_strdraw_fn != 0) {
        MH_STATUS cs = MH_CreateHook(
            reinterpret_cast<LPVOID>(g_wolf_strdraw_fn),
            reinterpret_cast<LPVOID>(&hook_wolf_strdraw_naked),
            &g_orig_wolf_strdraw
        );
        MH_STATUS es = (cs == MH_OK) ? MH_EnableHook(reinterpret_cast<LPVOID>(g_wolf_strdraw_fn)) : cs;
        if (cs == MH_OK && es == MH_OK) {
            g_wolf_strdraw_installed.store(true);
            okm::write_early_hook_log("wolf", "CStrDraw::Draw hook installed at " + hex_ptr(g_wolf_strdraw_fn));
        } else {
            okm::write_early_hook_log("wolf", "CStrDraw::Draw hook FAILED at " + hex_ptr(g_wolf_strdraw_fn) +
                                      " create=" + std::to_string(static_cast<int>(cs)) +
                                      " enable=" + std::to_string(static_cast<int>(es)));
        }
    }
    if (!g_wolf_parse_installed.load() && !g_wolf_strdraw_installed.load()) {
        if (discover_dxlib_draw_string_w() && g_dx_draw_target != 0) {
            if (MH_CreateHook(
                    reinterpret_cast<LPVOID>(g_dx_draw_target),
                    reinterpret_cast<LPVOID>(&hook_dxlib_draw_string_w_naked),
                    &g_orig_dx_draw_string_w
                ) == MH_OK && MH_EnableHook(reinterpret_cast<LPVOID>(g_dx_draw_target)) == MH_OK) {
                g_dx_hook_installed.store(true);
                okm::write_early_hook_log("wolf", "DXLib WCHAR_T fallback draw hook installed at " + hex_ptr(g_dx_draw_target));
            }
        } else {
            okm::write_early_hook_log("wolf", "No WOLF text hook target found; DB-only mode active");
        }
    }
#endif
#else
    okm::write_early_hook_log("wolf", "WOLF translation hooks disabled (modifier/locale-only mode)");
#endif

    okm::write_early_hook_log(
        "wolf",
        "sig/auto done: PE=" + hex_u32(g_pe_timestamp) +
        " sig=" + (g_matched_signature.empty() ? "none" : g_matched_signature) +
        " userDB=" + hex_ptr(g_user_db_addr) +
        " cDB=" + hex_ptr(g_cdata_db_addr) +
        " sysDB=" + hex_ptr(g_sys_db_addr) +
        " varMgr=" + hex_ptr(g_var_mgr_addr) +
        " calibrated=" + (g_layout_calibrated ? "1" : "0") +
        " typeStride=" + hex_u32(g_db_layout.type_stride) +
        " projStride=" + hex_u32(g_db_layout.project_type_stride)
    );

    {
        OkmRuntime* rt = okm_rt_connect(pipe_name.c_str(), on_rpc_request, nullptr);
        std::lock_guard<std::mutex> lock(g_rt_mutex);
        g_runtime = rt;
    }
    if (!g_runtime) {
        okm::write_early_hook_log("wolf", "okm_rt_connect failed");
        return 0;
    }
    okm::write_early_hook_log("wolf", "okm_rt_connect succeeded");

    std::string summary = "WOLF hook connected: PE=" + hex_u32(g_pe_timestamp) +
                          ", sig=" + (g_matched_signature.empty() ? "none (live scan ready)" : g_matched_signature) +
                          ", userDB=" + hex_ptr(g_user_db_addr) +
                          ", cDB=" + hex_ptr(g_cdata_db_addr) +
                          ", sysDB=" + hex_ptr(g_sys_db_addr) +
                          ", varMgr=" + hex_ptr(g_var_mgr_addr) +
                          ", typeStride=" + hex_u32(g_db_layout.type_stride) +
                          ", projStride=" + hex_u32(g_db_layout.project_type_stride);
    notify_log("info", summary);
    if (!jp_summary.empty()) {
        notify_log("info", jp_summary);
    }
    if (!g_wolf_hooks_diag_msg.empty()) {
        notify_log("info", g_wolf_hooks_diag_msg);
    }
    if (!g_dx_diag_msg.empty()) {
        notify_log("info", g_dx_diag_msg);
    }
    if (save_hook_ok) {
        notify_log("info", "WOLF save redirection active: Save/ -> " + save_redirect_dir);
    }

    bool has_static_db = (g_user_db_addr != 0 || g_cdata_db_addr != 0 || g_sys_db_addr != 0);
    std::string ver_label = g_matched_signature.empty() ? "WOLF Native" : ("WOLF " + g_matched_signature);
#if OKM_WOLF_TRANSLATION_ENABLED
    std::string caps_json = has_static_db
        ? "[\"wolfDb\",\"locks\",\"translation.runtime\"]"
        : "[\"wolfDb\",\"wolfMem\",\"locks\",\"translation.runtime\"]";
#else
    std::string caps_json = has_static_db
        ? "[\"wolfDb\",\"locks\"]"
        : "[\"wolfDb\",\"wolfMem\",\"locks\"]";
#endif
    std::string ready_json =
        "{\"engineId\":\"wolf-rpg\",\"engineVersion\":\"" + json_escape(ver_label) +
        "\",\"gameTitle\":\"WOLF RPG\","
        "\"capabilities\":" + caps_json + "}";
    {
        std::lock_guard<std::mutex> lock(g_rt_mutex);
        if (g_runtime) okm_rt_notify(g_runtime, "session.ready", ready_json.c_str());
    }

    g_lock_thread = CreateThread(nullptr, 0, lock_worker_proc, nullptr, 0, nullptr);
    return 0;
}

} // namespace

BOOL APIENTRY DllMain(HMODULE hModule, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(hModule);
        g_self_module = hModule;
        g_tls_in_save = TlsAlloc();
        g_tls_in_title = TlsAlloc();
        g_tls_in_dx = TlsAlloc();
        g_tls_in_parse = TlsAlloc();
        g_tls_in_strdraw = TlsAlloc();
        g_tls_in_glyph = TlsAlloc();
        g_tls_in_textout = TlsAlloc();
        g_running.store(true);
        HANDLE h = CreateThread(nullptr, 0, bootstrap_thread_proc, nullptr, 0, nullptr);
        if (h) CloseHandle(h);
    } else if (reason == DLL_PROCESS_DETACH) {
        g_running.store(false);
        if (g_lock_thread) {
            WaitForSingleObject(g_lock_thread, 500);
            CloseHandle(g_lock_thread);
            g_lock_thread = nullptr;
        }
        if (g_save_hooks_installed || g_dx_hook_installed.load() ||
            g_wolf_parse_installed.load() || g_wolf_strdraw_installed.load()) {
            MH_DisableHook(MH_ALL_HOOKS);
            MH_Uninitialize();
            g_save_hooks_installed = false;
            g_dx_hook_installed.store(false);
            g_wolf_parse_installed.store(false);
            g_wolf_strdraw_installed.store(false);
        }
        {
            std::lock_guard<std::mutex> flk(g_yahei_font_mu);
            for (const auto& kv : g_yahei_font_cache) {
                if (kv.second) DeleteObject(kv.second);
            }
            g_yahei_font_cache.clear();
        }
        if (g_tls_in_save != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_save); g_tls_in_save = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_title != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_title); g_tls_in_title = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_dx != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_dx); g_tls_in_dx = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_parse != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_parse); g_tls_in_parse = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_strdraw != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_strdraw); g_tls_in_strdraw = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_glyph != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_glyph); g_tls_in_glyph = TLS_OUT_OF_INDEXES; }
        if (g_tls_in_textout != TLS_OUT_OF_INDEXES) { TlsFree(g_tls_in_textout); g_tls_in_textout = TLS_OUT_OF_INDEXES; }
        std::lock_guard<std::mutex> lock(g_rt_mutex);
        if (g_runtime) {
            okm_rt_destroy(g_runtime);
            g_runtime = nullptr;
        }
    }
    return TRUE;
}
