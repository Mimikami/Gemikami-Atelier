#pragma once

#include <cwctype>
#include <string>

namespace okm::wolf_path {

inline std::wstring normalize_lower_w(std::wstring s) {
    for (auto& ch : s) {
        if (ch == L'/') ch = L'\\';
        else ch = static_cast<wchar_t>(std::towlower(ch));
    }
    return s;
}

struct SaveRedirectConfig {
    std::wstring game_dir_w;
    std::wstring game_dir_lower;
    std::wstring orig_dir_w;
    std::wstring redirect_dir_w;
    std::wstring redirect_dir_lower;
    std::wstring redirect_vol_rel_lower;
    std::wstring orig_vol_rel_w;
};

inline void init_save_redirect_config(SaveRedirectConfig& cfg,
                                      const std::wstring& game_dir_raw,
                                      const std::wstring& redirect_dir_raw) {
    cfg.redirect_dir_w = redirect_dir_raw;
    for (auto& ch : cfg.redirect_dir_w) {
        if (ch == L'/') ch = L'\\';
    }
    while (!cfg.redirect_dir_w.empty() && cfg.redirect_dir_w.back() == L'\\') {
        cfg.redirect_dir_w.pop_back();
    }
    cfg.redirect_dir_lower = normalize_lower_w(cfg.redirect_dir_w);

    cfg.game_dir_w = game_dir_raw;
    for (auto& ch : cfg.game_dir_w) {
        if (ch == L'/') ch = L'\\';
    }
    while (!cfg.game_dir_w.empty() && cfg.game_dir_w.back() == L'\\') {
        cfg.game_dir_w.pop_back();
    }
    cfg.game_dir_lower = normalize_lower_w(cfg.game_dir_w);
    cfg.orig_dir_w = cfg.game_dir_w.empty() ? L"" : (cfg.game_dir_w + L"\\Save");

    cfg.redirect_vol_rel_lower.clear();
    if (cfg.redirect_dir_lower.size() >= 3 && cfg.redirect_dir_lower[1] == L':') {
        cfg.redirect_vol_rel_lower = cfg.redirect_dir_lower.substr(2);
    }
    cfg.orig_vol_rel_w.clear();
    if (cfg.orig_dir_w.size() >= 3 && cfg.orig_dir_w[1] == L':') {
        cfg.orig_vol_rel_w = cfg.orig_dir_w.substr(2);
    }
}

inline bool rewrite_save_path_w(const SaveRedirectConfig& cfg,
                                const wchar_t* input,
                                std::wstring& out,
                                bool* matched_save_dir_root = nullptr) {
    if (matched_save_dir_root) *matched_save_dir_root = false;
    if (!input || !*input || cfg.redirect_dir_w.empty()) return false;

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
        tail = orig.substr(4);
    } else if (low.rfind(L".\\save\\", 0) == 0) {
        matched = true;
        tail = orig.substr(6);
    } else if (!cfg.game_dir_lower.empty()) {
        std::wstring prefix = cfg.game_dir_lower + L"\\save";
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
    out = cfg.redirect_dir_w + tail;
    return true;
}

inline bool unrewrite_save_path_w(const SaveRedirectConfig& cfg,
                                  const std::wstring& input,
                                  std::wstring& out) {
    if (input.empty() || cfg.redirect_dir_lower.empty() || cfg.orig_dir_w.empty()) return false;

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
    if (body_low == cfg.redirect_dir_lower) {
        out = prefix_orig + cfg.orig_dir_w;
        return true;
    }
    if (body_low.rfind(cfg.redirect_dir_lower + L"\\", 0) == 0) {
        out = prefix_orig + cfg.orig_dir_w + body_orig.substr(cfg.redirect_dir_lower.size());
        return true;
    }
    if (!cfg.redirect_vol_rel_lower.empty() && !cfg.orig_vol_rel_w.empty()) {
        if (body_low == cfg.redirect_vol_rel_lower) {
            out = prefix_orig + cfg.orig_vol_rel_w;
            return true;
        }
        if (body_low.rfind(cfg.redirect_vol_rel_lower + L"\\", 0) == 0) {
            out = prefix_orig + cfg.orig_vol_rel_w + body_orig.substr(cfg.redirect_vol_rel_lower.size());
            return true;
        }
    }
    return false;
}

} // namespace okm::wolf_path
