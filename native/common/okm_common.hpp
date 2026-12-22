#pragma once

#include <chrono>
#include <cstdint>
#include <cstdio>
#include <string>
#include <thread>
#include <vector>
#include "okm_runtime.h"

namespace okm {

struct AobPattern {
    std::vector<uint8_t> bytes;
    std::vector<bool> mask; // true = exact match, false = wildcard (??)
};

inline void append_utf8_codepoint(uint32_t cp, std::string& out) {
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

inline bool parse_json_string_at(const std::string& json, size_t& i, std::string& out) {
    if (i >= json.size() || json[i] != '"') return false;
    ++i;
    out.clear();
    while (i < json.size()) {
        char c = json[i++];
        if (c == '"') return true;
        if (c == '\\' && i < json.size()) {
            char esc = json[i++];
            switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    if (i + 4 <= json.size()) {
                        unsigned int u1 = 0;
                        if (std::sscanf(json.substr(i, 4).c_str(), "%4x", &u1) == 1) {
                            i += 4;
                            if (u1 >= 0xD800 && u1 <= 0xDBFF && i + 6 <= json.size() &&
                                json[i] == '\\' && json[i + 1] == 'u') {
                                unsigned int u2 = 0;
                                if (std::sscanf(json.substr(i + 2, 4).c_str(), "%4x", &u2) == 1 &&
                                    u2 >= 0xDC00 && u2 <= 0xDFFF) {
                                    i += 6;
                                    uint32_t cp = 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00));
                                    append_utf8_codepoint(cp, out);
                                    break;
                                }
                            }
                            append_utf8_codepoint(u1, out);
                        }
                    }
                    break;
                }
                default: out.push_back(esc); break;
            }
        } else {
            out.push_back(c);
        }
    }
    return false;
}

inline void skip_json_ws(const std::string& json, size_t& i) {
    while (i < json.size() &&
           (json[i] == ' ' || json[i] == '\t' || json[i] == '\r' || json[i] == '\n')) {
        ++i;
    }
}

inline bool skip_json_value(const std::string& json, size_t& i) {
    skip_json_ws(json, i);
    if (i >= json.size()) return false;
    char ch = json[i];
    if (ch == '"') {
        ++i;
        while (i < json.size()) {
            char c = json[i++];
            if (c == '\\') {
                if (i < json.size()) ++i;
            } else if (c == '"') {
                return true;
            }
        }
        return false;
    }
    if (ch == '{' || ch == '[') {
        int depth = 0;
        bool in_str = false;
        while (i < json.size()) {
            char c = json[i++];
            if (in_str) {
                if (c == '\\') {
                    if (i < json.size()) ++i;
                } else if (c == '"') {
                    in_str = false;
                }
                continue;
            }
            if (c == '"') {
                in_str = true;
            } else if (c == '{' || c == '[') {
                ++depth;
            } else if (c == '}' || c == ']') {
                --depth;
                if (depth == 0) return true;
            }
        }
        return false;
    }
    while (i < json.size() && json[i] != ',' && json[i] != '}' && json[i] != ']' &&
           json[i] != ' ' && json[i] != '\t' && json[i] != '\r' && json[i] != '\n') {
        ++i;
    }
    return true;
}

inline size_t find_top_level_json_value_pos(const std::string& json, const std::string& key) {
    size_t i = 0;
    skip_json_ws(json, i);
    if (i >= json.size() || json[i] != '{') return std::string::npos;
    ++i;
    std::string cur_key;
    while (i < json.size()) {
        skip_json_ws(json, i);
        while (i < json.size() && json[i] == ',') {
            ++i;
            skip_json_ws(json, i);
        }
        if (i >= json.size() || json[i] == '}') return std::string::npos;
        if (!parse_json_string_at(json, i, cur_key)) return std::string::npos;
        skip_json_ws(json, i);
        if (i >= json.size() || json[i] != ':') return std::string::npos;
        ++i;
        skip_json_ws(json, i);
        if (cur_key == key) return i;
        if (!skip_json_value(json, i)) return std::string::npos;
    }
    return std::string::npos;
}

inline std::string extract_top_level_json_string(const std::string& json, const std::string& key) {
    size_t pos = find_top_level_json_value_pos(json, key);
    if (pos == std::string::npos || pos >= json.size() || json[pos] != '"') return {};
    std::string out;
    if (!parse_json_string_at(json, pos, out)) return {};
    return out;
}

inline bool extract_top_level_json_bool(const std::string& json, const std::string& key, bool default_val = false) {
    size_t pos = find_top_level_json_value_pos(json, key);
    if (pos == std::string::npos) return default_val;
    if (json.compare(pos, 4, "true") == 0) return true;
    if (json.compare(pos, 5, "false") == 0) return false;
    return default_val;
}

inline std::string extract_json_string(const std::string& json, const std::string& key) {
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return {};
    auto colon = json.find(':', pos + needle.size());
    if (colon == std::string::npos) return {};
    auto i = colon + 1;
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\r' || json[i] == '\n')) {
        ++i;
    }
    if (i >= json.size() || json[i] != '"') return {};
    ++i;
    std::string out;
    while (i < json.size()) {
        char c = json[i++];
        if (c == '"') return out;
        if (c == '\\' && i < json.size()) {
            char esc = json[i++];
            switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                default: out.push_back(esc); break;
            }
        } else {
            out.push_back(c);
        }
    }
    return {};
}

inline int extract_json_int(const std::string& json, const std::string& key, int default_val = 0) {
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return default_val;
    auto colon = json.find(':', pos + needle.size());
    if (colon == std::string::npos) return default_val;
    auto i = colon + 1;
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\r' || json[i] == '\n')) {
        ++i;
    }
    if (i >= json.size()) return default_val;
    bool neg = false;
    if (json[i] == '-') {
        neg = true;
        ++i;
    }
    if (i >= json.size() || json[i] < '0' || json[i] > '9') return default_val;
    int val = 0;
    while (i < json.size() && json[i] >= '0' && json[i] <= '9') {
        val = val * 10 + (json[i] - '0');
        ++i;
    }
    return neg ? -val : val;
}

inline bool extract_json_bool(const std::string& json, const std::string& key, bool default_val = false) {
    std::string needle = "\"" + key + "\"";
    auto pos = json.find(needle);
    if (pos == std::string::npos) return default_val;
    auto colon = json.find(':', pos + needle.size());
    if (colon == std::string::npos) return default_val;
    auto i = colon + 1;
    while (i < json.size() && (json[i] == ' ' || json[i] == '\t' || json[i] == '\r' || json[i] == '\n')) {
        ++i;
    }
    if (json.compare(i, 4, "true") == 0) return true;
    if (json.compare(i, 5, "false") == 0) return false;
    return default_val;
}

inline std::string json_escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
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
    return out;
}

inline bool read_boot_config_retry(uint32_t pid, std::string& out_json, int max_wait_ms = 2000) {
    std::vector<char> buf(4096, '\0');
    int waited = 0;
    for (;;) {
        int32_t rc = okm_rt_read_boot_config(pid, buf.data(), buf.size());
        if (rc < 0) {
            buf.resize(static_cast<size_t>(-rc) + 1, '\0');
            rc = okm_rt_read_boot_config(pid, buf.data(), buf.size());
        }
        if (rc == 0) {
            out_json.assign(buf.data());
            return true;
        }
        if (waited >= max_wait_ms) {
            return false;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(25));
        waited += 25;
    }
}

} // namespace okm
