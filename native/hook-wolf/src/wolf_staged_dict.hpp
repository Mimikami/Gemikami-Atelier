#pragma once

#include <sstream>
#include <string>
#include <unordered_map>
#include <unordered_set>

#include "okm_common.hpp"

namespace okm {
namespace wolf_dict {

struct WolfTransDictData {
    std::unordered_map<std::string, std::string> dict;
    std::unordered_map<std::wstring, std::wstring> dict_w;
    std::unordered_set<std::wstring> outputs_w;
    std::unordered_set<std::string> outputs_raw;
    std::unordered_set<std::string> output_sigs;

    void clear() {
        dict.clear();
        dict_w.clear();
        outputs_w.clear();
        outputs_raw.clear();
        output_sigs.clear();
    }
};

struct StagedWolfTransDict {
    bool active = false;
    std::string tx_id;
    WolfTransDictData data;
};

struct WolfDictRefs {
    std::unordered_map<std::string, std::string>& dict;
    std::unordered_map<std::wstring, std::wstring>& dict_w;
    std::unordered_set<std::wstring>& outputs_w;
    std::unordered_set<std::string>& outputs_raw;
    std::unordered_set<std::string>& output_sigs;

    void clear() {
        dict.clear();
        dict_w.clear();
        outputs_w.clear();
        outputs_raw.clear();
        output_sigs.clear();
    }

    void swap_with(WolfTransDictData& other) {
        dict.swap(other.dict);
        dict_w.swap(other.dict_w);
        outputs_w.swap(other.outputs_w);
        outputs_raw.swap(other.outputs_raw);
        output_sigs.swap(other.output_sigs);
    }
};

inline std::unordered_map<std::string, std::string> parse_top_level_string_map(
    const std::string& json,
    const std::string& key
) {
    std::unordered_map<std::string, std::string> res;
    size_t pos = okm::find_top_level_json_value_pos(json, key);
    if (pos == std::string::npos || pos >= json.size() || json[pos] != '{') return res;
    ++pos;
    while (pos < json.size()) {
        okm::skip_json_ws(json, pos);
        while (pos < json.size() && json[pos] == ',') {
            ++pos;
            okm::skip_json_ws(json, pos);
        }
        if (pos >= json.size() || json[pos] == '}') break;
        std::string k;
        if (!okm::parse_json_string_at(json, pos, k)) break;
        okm::skip_json_ws(json, pos);
        if (pos >= json.size() || json[pos] != ':') break;
        ++pos;
        okm::skip_json_ws(json, pos);
        if (pos < json.size() && json[pos] == '"') {
            std::string v;
            if (!okm::parse_json_string_at(json, pos, v)) break;
            if (!k.empty() && !v.empty()) {
                res[std::move(k)] = std::move(v);
            }
        } else {
            if (!okm::skip_json_value(json, pos)) break;
        }
    }
    return res;
}

struct SetEntriesResult {
    bool ok = true;
    bool aborted = false;
    bool staged = false;
    bool committed = false;
    bool did_apply_active = false;
    size_t added = 0;
    size_t staged_size = 0;
    size_t dict_size = 0;
    std::string error;

    std::string to_json() const {
        std::ostringstream oss;
        if (aborted) {
            oss << "{\"ok\":1,\"aborted\":1,\"dictSize\":" << dict_size << "}";
        } else if (staged && !committed) {
            oss << "{\"ok\":1,\"added\":" << added << ",\"staged\":1,\"stagedSize\":" << staged_size
                << ",\"dictSize\":" << dict_size << "}";
        } else if (committed) {
            oss << "{\"ok\":1,\"added\":" << added << ",\"committed\":1,\"dictSize\":" << dict_size << "}";
        } else {
            oss << "{\"ok\":1,\"added\":" << added << ",\"dictSize\":" << dict_size << "}";
        }
        return oss.str();
    }
};

template <typename InsertFn>
inline SetEntriesResult apply_set_entries_params(
    const std::string& params_json,
    WolfDictRefs active,
    StagedWolfTransDict& staged_state,
    InsertFn&& insert_entry
) {
    SetEntriesResult res;
    bool replace = okm::extract_top_level_json_bool(params_json, "replace", false);
    bool staged = okm::extract_top_level_json_bool(params_json, "staged", false);
    bool commit = okm::extract_top_level_json_bool(params_json, "commit", false);
    bool abort_tx = okm::extract_top_level_json_bool(params_json, "abort", false);
    std::string tx_id = okm::extract_top_level_json_string(params_json, "txId");

    if (abort_tx) {
        if (staged_state.active &&
            (tx_id.empty() || staged_state.tx_id.empty() || staged_state.tx_id == tx_id)) {
            staged_state = StagedWolfTransDict{};
        }
        res.aborted = true;
        res.dict_size = active.dict.size();
        return res;
    }

    auto incoming = parse_top_level_string_map(params_json, "entries");
    if (staged || commit) {
        if (replace) {
            staged_state = StagedWolfTransDict{};
            staged_state.active = true;
            staged_state.tx_id = tx_id;
        } else if (!staged_state.active) {
            res.ok = false;
            res.error = "translation.setEntries staged transaction not initialized";
            res.dict_size = active.dict.size();
            return res;
        } else if (staged_state.tx_id != tx_id) {
            res.ok = false;
            res.error = "translation.setEntries staged txId mismatch";
            res.dict_size = active.dict.size();
            return res;
        }

        WolfDictRefs staged_refs{
            staged_state.data.dict,
            staged_state.data.dict_w,
            staged_state.data.outputs_w,
            staged_state.data.outputs_raw,
            staged_state.data.output_sigs,
        };
        for (const auto& kv : incoming) {
            if (insert_entry(staged_refs, kv.first, kv.second)) {
                ++res.added;
            }
        }
        if (commit) {
            active.swap_with(staged_state.data);
            staged_state = StagedWolfTransDict{};
            res.committed = true;
            res.did_apply_active = true;
        } else {
            res.staged = true;
            res.staged_size = staged_state.data.dict.size();
        }
        res.dict_size = active.dict.size();
        return res;
    }

    if (replace) {
        staged_state = StagedWolfTransDict{};
        active.clear();
    }
    for (const auto& kv : incoming) {
        if (insert_entry(active, kv.first, kv.second)) {
            ++res.added;
        }
    }
    res.did_apply_active = res.added > 0;
    res.dict_size = active.dict.size();
    return res;
}

} // namespace wolf_dict
} // namespace okm
