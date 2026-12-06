#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <MinHook.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cwctype>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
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
std::wstring g_save_redirect_dir_w;
std::string g_save_redirect_dir_utf8;
thread_local bool g_in_save_hook = false;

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

std::wstring normalize_lower_w(std::wstring s) {
    for (auto& ch : s) {
        if (ch == L'/') ch = L'\\';
        else ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return s;
}

bool rewrite_save_path_w(LPCWSTR input, std::wstring& out) {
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
    if (low == L"save" || low == L".\\save") {
        matched = true;
    } else if (low.rfind(L"save\\", 0) == 0) {
        matched = true;
        tail = orig.substr(4); // starts with '\' or '/'
    } else if (low.rfind(L".\\save\\", 0) == 0) {
        matched = true;
        tail = orig.substr(6);
    } else if (!g_save_game_dir_lower.empty()) {
        std::wstring prefix = g_save_game_dir_lower + L"\\save";
        if (low == prefix) {
            matched = true;
        } else if (low.rfind(prefix + L"\\", 0) == 0) {
            matched = true;
            tail = orig.substr(prefix.size());
        }
    }
    if (!matched) return false;

    for (auto& ch : tail) {
        if (ch == L'/') ch = L'\\';
    }
    out = g_save_redirect_dir_w + tail;
    return true;
}

HANDLE WINAPI hook_CreateFileW(LPCWSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
                               LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
                               DWORD dwFlagsAndAttributes, HANDLE hTemplateFile) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            HANDLE h = g_orig_CreateFileW(redir.c_str(), dwDesiredAccess, dwShareMode,
                                          lpSecurityAttributes, dwCreationDisposition,
                                          dwFlagsAndAttributes, hTemplateFile);
            g_in_save_hook = false;
            return h;
        }
    }
    return g_orig_CreateFileW(lpFileName, dwDesiredAccess, dwShareMode,
                              lpSecurityAttributes, dwCreationDisposition,
                              dwFlagsAndAttributes, hTemplateFile);
}

HANDLE WINAPI hook_CreateFileA(LPCSTR lpFileName, DWORD dwDesiredAccess, DWORD dwShareMode,
                               LPSECURITY_ATTRIBUTES lpSecurityAttributes, DWORD dwCreationDisposition,
                               DWORD dwFlagsAndAttributes, HANDLE hTemplateFile) {
    if (!g_in_save_hook && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            g_in_save_hook = true;
            HANDLE h = g_orig_CreateFileW(redir.c_str(), dwDesiredAccess, dwShareMode,
                                          lpSecurityAttributes, dwCreationDisposition,
                                          dwFlagsAndAttributes, hTemplateFile);
            g_in_save_hook = false;
            return h;
        }
    }
    return g_orig_CreateFileA(lpFileName, dwDesiredAccess, dwShareMode,
                              lpSecurityAttributes, dwCreationDisposition,
                              dwFlagsAndAttributes, hTemplateFile);
}

BOOL WINAPI hook_CreateDirectoryW(LPCWSTR lpPathName, LPSECURITY_ATTRIBUTES lpSecurityAttributes) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpPathName, redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_CreateDirectoryW(redir.c_str(), lpSecurityAttributes);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_CreateDirectoryW(lpPathName, lpSecurityAttributes);
}

BOOL WINAPI hook_CreateDirectoryA(LPCSTR lpPathName, LPSECURITY_ATTRIBUTES lpSecurityAttributes) {
    if (!g_in_save_hook && lpPathName) {
        std::wstring w = acp_to_wide(lpPathName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_CreateDirectoryW(redir.c_str(), lpSecurityAttributes);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_CreateDirectoryA(lpPathName, lpSecurityAttributes);
}

HANDLE WINAPI hook_FindFirstFileW(LPCWSTR lpFileName, LPWIN32_FIND_DATAW lpFindFileData) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            HANDLE h = g_orig_FindFirstFileW(redir.c_str(), lpFindFileData);
            g_in_save_hook = false;
            return h;
        }
    }
    return g_orig_FindFirstFileW(lpFileName, lpFindFileData);
}

HANDLE WINAPI hook_FindFirstFileA(LPCSTR lpFileName, LPWIN32_FIND_DATAA lpFindFileData) {
    if (!g_in_save_hook && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            std::string redir_a = wide_to_acp(redir);
            g_in_save_hook = true;
            HANDLE h = g_orig_FindFirstFileA(redir_a.c_str(), lpFindFileData);
            g_in_save_hook = false;
            return h;
        }
    }
    return g_orig_FindFirstFileA(lpFileName, lpFindFileData);
}

DWORD WINAPI hook_GetFileAttributesW(LPCWSTR lpFileName) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            DWORD res = g_orig_GetFileAttributesW(redir.c_str());
            g_in_save_hook = false;
            return res;
        }
    }
    return g_orig_GetFileAttributesW(lpFileName);
}

DWORD WINAPI hook_GetFileAttributesA(LPCSTR lpFileName) {
    if (!g_in_save_hook && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            g_in_save_hook = true;
            DWORD res = g_orig_GetFileAttributesW(redir.c_str());
            g_in_save_hook = false;
            return res;
        }
    }
    return g_orig_GetFileAttributesA(lpFileName);
}

HANDLE WINAPI hook_FindFirstFileExW(LPCWSTR lpFileName, FINDEX_INFO_LEVELS fInfoLevelId, LPVOID lpFindFileData,
                                    FINDEX_SEARCH_OPS fSearchOp, LPVOID lpSearchFilter, DWORD dwAdditionalFlags) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            HANDLE h = g_orig_FindFirstFileExW(redir.c_str(), fInfoLevelId, lpFindFileData,
                                             fSearchOp, lpSearchFilter, dwAdditionalFlags);
            g_in_save_hook = false;
            return h;
        }
    }
    return g_orig_FindFirstFileExW(lpFileName, fInfoLevelId, lpFindFileData,
                                   fSearchOp, lpSearchFilter, dwAdditionalFlags);
}

BOOL WINAPI hook_GetFileAttributesExW(LPCWSTR lpFileName, GET_FILEEX_INFO_LEVELS fInfoLevelId, LPVOID lpFileInformation) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_GetFileAttributesExW(redir.c_str(), fInfoLevelId, lpFileInformation);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_GetFileAttributesExW(lpFileName, fInfoLevelId, lpFileInformation);
}

BOOL WINAPI hook_GetFileAttributesExA(LPCSTR lpFileName, GET_FILEEX_INFO_LEVELS fInfoLevelId, LPVOID lpFileInformation) {
    if (!g_in_save_hook && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_GetFileAttributesExW(redir.c_str(), fInfoLevelId, lpFileInformation);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_GetFileAttributesExA(lpFileName, fInfoLevelId, lpFileInformation);
}

BOOL WINAPI hook_DeleteFileW(LPCWSTR lpFileName) {
    if (!g_in_save_hook) {
        std::wstring redir;
        if (rewrite_save_path_w(lpFileName, redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_DeleteFileW(redir.c_str());
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_DeleteFileW(lpFileName);
}

BOOL WINAPI hook_DeleteFileA(LPCSTR lpFileName) {
    if (!g_in_save_hook && lpFileName) {
        std::wstring w = acp_to_wide(lpFileName);
        std::wstring redir;
        if (rewrite_save_path_w(w.c_str(), redir)) {
            g_in_save_hook = true;
            BOOL ok = g_orig_DeleteFileW(redir.c_str());
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_DeleteFileA(lpFileName);
}

BOOL WINAPI hook_MoveFileW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName) {
    if (!g_in_save_hook) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_MoveFileW(m_src ? r_src.c_str() : lpExistingFileName,
                                       m_dst ? r_dst.c_str() : lpNewFileName);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_MoveFileW(lpExistingFileName, lpNewFileName);
}

BOOL WINAPI hook_MoveFileA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName) {
    if (!g_in_save_hook && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_MoveFileW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr));
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_MoveFileA(lpExistingFileName, lpNewFileName);
}

BOOL WINAPI hook_MoveFileExW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName, DWORD dwFlags) {
    if (!g_in_save_hook) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_MoveFileExW(m_src ? r_src.c_str() : lpExistingFileName,
                                         m_dst ? r_dst.c_str() : lpNewFileName, dwFlags);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_MoveFileExW(lpExistingFileName, lpNewFileName, dwFlags);
}

BOOL WINAPI hook_MoveFileExA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName, DWORD dwFlags) {
    if (!g_in_save_hook && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_MoveFileExW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr),
                dwFlags);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_MoveFileExA(lpExistingFileName, lpNewFileName, dwFlags);
}

BOOL WINAPI hook_CopyFileW(LPCWSTR lpExistingFileName, LPCWSTR lpNewFileName, BOOL bFailIfExists) {
    if (!g_in_save_hook) {
        std::wstring r_src, r_dst;
        bool m_src = rewrite_save_path_w(lpExistingFileName, r_src);
        bool m_dst = rewrite_save_path_w(lpNewFileName, r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_CopyFileW(m_src ? r_src.c_str() : lpExistingFileName,
                                       m_dst ? r_dst.c_str() : lpNewFileName, bFailIfExists);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_CopyFileW(lpExistingFileName, lpNewFileName, bFailIfExists);
}

BOOL WINAPI hook_CopyFileA(LPCSTR lpExistingFileName, LPCSTR lpNewFileName, BOOL bFailIfExists) {
    if (!g_in_save_hook && (lpExistingFileName || lpNewFileName)) {
        std::wstring w_src = lpExistingFileName ? acp_to_wide(lpExistingFileName) : L"";
        std::wstring w_dst = lpNewFileName ? acp_to_wide(lpNewFileName) : L"";
        std::wstring r_src, r_dst;
        bool m_src = lpExistingFileName && rewrite_save_path_w(w_src.c_str(), r_src);
        bool m_dst = lpNewFileName && rewrite_save_path_w(w_dst.c_str(), r_dst);
        if (m_src || m_dst) {
            g_in_save_hook = true;
            BOOL ok = g_orig_CopyFileW(
                m_src ? r_src.c_str() : (lpExistingFileName ? w_src.c_str() : nullptr),
                m_dst ? r_dst.c_str() : (lpNewFileName ? w_dst.c_str() : nullptr),
                bFailIfExists);
            g_in_save_hook = false;
            return ok;
        }
    }
    return g_orig_CopyFileA(lpExistingFileName, lpNewFileName, bFailIfExists);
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

    g_save_game_dir_lower = normalize_lower_w(utf8_to_wide(game_dir_utf8));
    while (!g_save_game_dir_lower.empty() && g_save_game_dir_lower.back() == L'\\') {
        g_save_game_dir_lower.pop_back();
    }

    std::error_code ec;
    std::filesystem::create_directories(std::filesystem::path(g_save_redirect_dir_w), ec);

    if (MH_Initialize() != MH_OK) {
        return false;
    }
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    if (!k32) return false;

    auto hook_api = [&](const char* name, LPVOID detour, LPVOID* orig) {
        FARPROC p = GetProcAddress(k32, name);
        if (!p) return;
        if (MH_CreateHook(reinterpret_cast<LPVOID>(p), detour, orig) == MH_OK) {
            MH_EnableHook(reinterpret_cast<LPVOID>(p));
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
    g_save_hooks_installed = true;
    return true;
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

    reply_err(req_id, -32601, "Method not supported by WOLF hook: " + m);
}

DWORD WINAPI bootstrap_thread_proc(LPVOID) {
    DWORD pid = GetCurrentProcessId();
    okm::write_early_hook_log("wolf", "bootstrap_thread started");
    std::vector<char> buf(8192);
    int32_t rc = okm_rt_read_boot_config(pid, buf.data(), buf.size());
    if (rc < 0) {
        buf.resize(static_cast<size_t>(-rc) + 1);
        rc = okm_rt_read_boot_config(pid, buf.data(), buf.size());
    }
    if (rc != 0) {
        okm::write_early_hook_log("wolf", "okm_rt_read_boot_config failed rc=" + std::to_string(rc));
        return 0;
    }

    std::string boot_json(buf.data());
    std::string pipe_name = okm::extract_json_string(boot_json, "pipeName");
    std::string runtime_dir = okm::extract_json_string(boot_json, "runtimeDir");
    std::string game_dir = okm::extract_json_string(boot_json, "gameDir");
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
    if (save_hook_ok) {
        notify_log("info", "WOLF save redirection active: Save/ -> " + save_redirect_dir);
    }

    bool has_static_db = (g_user_db_addr != 0 || g_cdata_db_addr != 0 || g_sys_db_addr != 0);
    std::string ver_label = g_matched_signature.empty() ? "WOLF Native" : ("WOLF " + g_matched_signature);
    std::string caps_json = has_static_db
        ? "[\"wolfDb\",\"locks\"]"
        : "[\"wolfDb\",\"wolfMem\",\"locks\"]";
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
        if (g_save_hooks_installed) {
            MH_DisableHook(MH_ALL_HOOKS);
            MH_Uninitialize();
            g_save_hooks_installed = false;
        }
        std::lock_guard<std::mutex> lock(g_rt_mutex);
        if (g_runtime) {
            okm_rt_destroy(g_runtime);
            g_runtime = nullptr;
        }
    }
    return TRUE;
}
