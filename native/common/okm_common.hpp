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
