#pragma once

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
