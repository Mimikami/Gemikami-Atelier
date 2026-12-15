#pragma once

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
