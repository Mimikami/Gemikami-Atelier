#pragma once

#include <cstdint>
#include <string>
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

} // namespace okm
