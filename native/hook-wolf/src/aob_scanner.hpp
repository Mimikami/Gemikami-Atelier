#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <psapi.h>
#include <cstdint>
#include <cstring>
#include <optional>
#include <sstream>
#include <string>
#include <vector>
#include "okm_common.hpp"

namespace okm {

inline std::optional<AobPattern> parse_aob_pattern(const std::string& pattern) {
    AobPattern out;
    std::istringstream iss(pattern);
    std::string tok;
    while (iss >> tok) {
        if (tok == "?" || tok == "??") {
            out.bytes.push_back(0);
            out.mask.push_back(false);
        } else {
            char* end = nullptr;
            unsigned long val = std::strtoul(tok.c_str(), &end, 16);
            if (!end || *end != '\0' || val > 0xFF) {
                return std::nullopt;
            }
            out.bytes.push_back(static_cast<uint8_t>(val));
            out.mask.push_back(true);
        }
    }
    if (out.bytes.empty()) return std::nullopt;
    return out;
}

inline uintptr_t scan_module_aob(HMODULE module, const AobPattern& pat) {
    if (!module || pat.bytes.empty()) return 0;
    MODULEINFO mi{};
    if (!GetModuleInformation(GetCurrentProcess(), module, &mi, sizeof(mi))) {
        return 0;
    }
    const uintptr_t mod_start = reinterpret_cast<uintptr_t>(mi.lpBaseOfDll);
    const uintptr_t mod_end = mod_start + static_cast<uintptr_t>(mi.SizeOfImage);
    const size_t plen = pat.bytes.size();
    if (mi.SizeOfImage < plen) return 0;

    const DWORD readable_mask = PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY |
                                PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;

    uintptr_t cur = mod_start;
    MEMORY_BASIC_INFORMATION mbi{};
    while (cur < mod_end && VirtualQuery(reinterpret_cast<LPCVOID>(cur), &mbi, sizeof(mbi)) == sizeof(mbi)) {
        uintptr_t reg_start = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
        uintptr_t reg_end = reg_start + mbi.RegionSize;
        if (reg_end <= cur) break;

        uintptr_t scan_start = reg_start > mod_start ? reg_start : mod_start;
        uintptr_t scan_end = reg_end < mod_end ? reg_end : mod_end;

        bool readable = (mbi.State == MEM_COMMIT) &&
                        ((mbi.Protect & readable_mask) != 0) &&
                        ((mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) == 0);

        if (readable && scan_end > scan_start && (scan_end - scan_start) >= plen) {
            constexpr size_t kChunk = 65536;
            std::vector<uint8_t> buf(kChunk + plen);
            HANDLE self = GetCurrentProcess();
            uintptr_t pos = scan_start;
            while (pos < scan_end) {
                size_t to_read = static_cast<size_t>(scan_end - pos);
                if (to_read > kChunk + plen - 1) to_read = kChunk + plen - 1;
                SIZE_T got = 0;
                if (ReadProcessMemory(self, reinterpret_cast<LPCVOID>(pos), buf.data(), to_read, &got) && got >= plen) {
                    size_t limit = static_cast<size_t>(got) - plen;
                    for (size_t i = 0; i <= limit; ++i) {
                        bool matched = true;
                        for (size_t j = 0; j < plen; ++j) {
                            if (pat.mask[j] && buf[i + j] != pat.bytes[j]) {
                                matched = false;
                                break;
                            }
                        }
                        if (matched) {
                            return pos + i;
                        }
                    }
                }
                if (pos + kChunk >= scan_end) break;
                pos += kChunk;
            }
        }
        cur = reg_end;
    }
    return 0;
}

inline bool is_readable_mem(uintptr_t addr, size_t len) {
    if (addr == 0 || len == 0) return false;
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(reinterpret_cast<LPCVOID>(addr), &mbi, sizeof(mbi)) != sizeof(mbi)) {
        return false;
    }
    if (mbi.State != MEM_COMMIT) return false;
    if ((mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) != 0) return false;
    const DWORD readable_mask = PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY |
                                PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    if ((mbi.Protect & readable_mask) == 0) return false;
    uintptr_t region_start = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
    uintptr_t region_end = region_start + mbi.RegionSize;
    return addr >= region_start && addr + len <= region_end;
}

inline bool is_writable_mem(uintptr_t addr, size_t len) {
    if (addr == 0 || len == 0) return false;
    MEMORY_BASIC_INFORMATION mbi{};
    if (VirtualQuery(reinterpret_cast<LPCVOID>(addr), &mbi, sizeof(mbi)) != sizeof(mbi)) {
        return false;
    }
    if (mbi.State != MEM_COMMIT) return false;
    if ((mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) != 0) return false;
    const DWORD writable_mask = PAGE_READWRITE | PAGE_WRITECOPY |
                                PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    if ((mbi.Protect & writable_mask) == 0) return false;
    uintptr_t region_start = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
    uintptr_t region_end = region_start + mbi.RegionSize;
    return addr >= region_start && addr + len <= region_end;
}

inline bool safe_read_bytes(uintptr_t addr, void* out, size_t len) {
    if (addr == 0 || out == nullptr || len == 0) return false;
    SIZE_T got = 0;
    return ReadProcessMemory(GetCurrentProcess(), reinterpret_cast<LPCVOID>(addr), out, len, &got) &&
           got == len;
}

inline bool safe_write_bytes(uintptr_t addr, const void* src, size_t len) {
    if (addr == 0 || src == nullptr || len == 0) return false;
    if (!is_writable_mem(addr, len)) return false;
    SIZE_T written = 0;
    return WriteProcessMemory(GetCurrentProcess(), reinterpret_cast<LPVOID>(addr), src, len, &written) &&
           written == len;
}

inline bool safe_read_i32(uintptr_t addr, int32_t& out) {
    return safe_read_bytes(addr, &out, sizeof(out));
}

inline bool safe_write_i32(uintptr_t addr, int32_t val) {
    return safe_write_bytes(addr, &val, sizeof(val));
}

inline bool safe_read_u32(uintptr_t addr, uint32_t& out) {
    return safe_read_bytes(addr, &out, sizeof(out));
}

inline uint32_t get_module_pe_timestamp(HMODULE module) {
    if (!module) return 0;
    uintptr_t base = reinterpret_cast<uintptr_t>(module);
    if (!is_readable_mem(base, sizeof(IMAGE_DOS_HEADER))) return 0;
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) return 0;
    uintptr_t nt_addr = base + static_cast<uintptr_t>(dos->e_lfanew);
    if (!is_readable_mem(nt_addr, sizeof(DWORD) + sizeof(IMAGE_FILE_HEADER))) return 0;
    uint32_t sig = 0;
    std::memcpy(&sig, reinterpret_cast<const void*>(nt_addr), sizeof(sig));
    if (sig != IMAGE_NT_SIGNATURE) return 0;
    const auto* fh = reinterpret_cast<const IMAGE_FILE_HEADER*>(nt_addr + sizeof(DWORD));
    return fh->TimeDateStamp;
}

inline uintptr_t resolve_aob_target(uintptr_t match_addr, int32_t offset, const std::string& kind) {
    if (match_addr == 0) return 0;
    intptr_t target = static_cast<intptr_t>(match_addr) + static_cast<intptr_t>(offset);
    if (target <= 0) return 0;
    uintptr_t addr = static_cast<uintptr_t>(target);
    if (kind == "direct") {
        return addr;
    }
    if (kind == "deref32") {
        uint32_t val = 0;
        if (!safe_read_u32(addr, val)) return 0;
        return static_cast<uintptr_t>(val);
    }
    if (kind == "rel32") {
        int32_t rel = 0;
        if (!safe_read_i32(addr, rel)) return 0;
        intptr_t dest = static_cast<intptr_t>(addr) + 4 + static_cast<intptr_t>(rel);
        return dest > 0 ? static_cast<uintptr_t>(dest) : 0;
    }
    return 0;
}

} // namespace okm
