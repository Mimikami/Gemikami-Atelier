#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "okm_common.hpp"
#include "aob_scanner.hpp"
#include "wolf_save_path.hpp"

namespace {

int g_failures = 0;

#define EXPECT_TRUE(cond) \
    do { \
        if (!(cond)) { \
            std::fprintf(stderr, "FAIL [%s:%d]: %s\n", __FILE__, __LINE__, #cond); \
            ++g_failures; \
        } \
    } while (0)

#define EXPECT_EQ(a, b) \
    do { \
        if (!((a) == (b))) { \
            std::fprintf(stderr, "FAIL [%s:%d]: %s != %s\n", __FILE__, __LINE__, #a, #b); \
            ++g_failures; \
        } \
    } while (0)

void test_json_helpers() {
    const std::string json =
        R"({"pipeName":"\\\\.\\pipe\\okm.1234","saveRedirectDir":"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami","cdpPort":9222,"offset":-12,"jpLocale":true})";

    EXPECT_EQ(okm::extract_json_string(json, "pipeName"), std::string("\\\\.\\pipe\\okm.1234"));
    EXPECT_EQ(
        okm::extract_json_string(json, "saveRedirectDir"),
        std::string("D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami")
    );
    EXPECT_EQ(okm::extract_json_string(json, "missing"), std::string(""));
    EXPECT_EQ(okm::extract_json_int(json, "cdpPort", 0), 9222);
    EXPECT_EQ(okm::extract_json_int(json, "offset", 0), -12);
    EXPECT_EQ(okm::extract_json_int(json, "missingInt", 42), 42);
    EXPECT_TRUE(okm::extract_json_bool(json, "jpLocale", false));
    EXPECT_TRUE(!okm::extract_json_bool(json, "missingBool", false));
}

void test_aob_scanner() {
    auto pat = okm::parse_aob_pattern("55 8B EC ?? 83 EC ?");
    EXPECT_TRUE(pat.has_value());
    EXPECT_EQ(pat->bytes.size(), static_cast<size_t>(7));
    EXPECT_TRUE(pat->mask[0] && pat->mask[1] && pat->mask[2]);
    EXPECT_TRUE(!pat->mask[3] && !pat->mask[6]);

    EXPECT_TRUE(!okm::parse_aob_pattern("").has_value());
    EXPECT_TRUE(!okm::parse_aob_pattern("55 ZZ").has_value());
    EXPECT_TRUE(!okm::parse_aob_pattern("1FF").has_value());

    // Self-module scan for DOS 'MZ' header at module base
    auto mz = okm::parse_aob_pattern("4D 5A");
    EXPECT_TRUE(mz.has_value());
    HMODULE self_mod = GetModuleHandleW(nullptr);
    uintptr_t hit = okm::scan_module_aob(self_mod, *mz);
    EXPECT_EQ(hit, reinterpret_cast<uintptr_t>(self_mod));
}

void test_wolf_save_path() {
    okm::wolf_path::SaveRedirectConfig cfg;
    const std::wstring game_dir = L"D:\\Downloads\\藍華絢濫(Ver1.00)\\";
    const std::wstring redir_dir = L"D:/Downloads/藍華絢濫(Ver1.00)/Save_Gemikami/";
    okm::wolf_path::init_save_redirect_config(cfg, game_dir, redir_dir);

    std::wstring out;
    bool is_root = false;

    // Forward relative & absolute
    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"Save/SystemData.sav", out, &is_root));
    EXPECT_TRUE(!is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav"));

    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L".\\Save\\Data01.sav", out, &is_root));
    EXPECT_TRUE(!is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\Data01.sav"));

    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save\\SystemData.sav", out, &is_root));
    EXPECT_TRUE(!is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav"));

    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"\\\\?\\D:\\Downloads\\藍華絢濫(Ver1.00)\\Save\\SystemData.sav", out, &is_root));
    EXPECT_TRUE(!is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav"));

    // Exact directory root queries (FindFirstFile masking)
    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"Save", out, &is_root));
    EXPECT_TRUE(is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami"));

    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"Save/", out, &is_root));
    EXPECT_TRUE(is_root);
    EXPECT_EQ(out, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami"));

    EXPECT_TRUE(okm::wolf_path::rewrite_save_path_w(cfg, L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save", out, &is_root));
    EXPECT_TRUE(is_root);

    // Non-save paths must NOT match
    EXPECT_TRUE(!okm::wolf_path::rewrite_save_path_w(cfg, L"Data/BasicData/Game.dat", out, &is_root));
    EXPECT_TRUE(!okm::wolf_path::rewrite_save_path_w(cfg, L"Save_Gemikami/SystemData.sav", out, &is_root));

    // Reverse mapping: full drive path, \\?\ prefix, exact dir, volume-relative
    std::wstring mapped;
    EXPECT_TRUE(okm::wolf_path::unrewrite_save_path_w(
        cfg, L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav", mapped));
    EXPECT_EQ(mapped, std::wstring(L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Save\\SystemData.sav"));

    EXPECT_TRUE(okm::wolf_path::unrewrite_save_path_w(
        cfg, L"\\\\?\\D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav", mapped));
    EXPECT_EQ(mapped, std::wstring(L"\\\\?\\D:\\Downloads\\藍華絢濫(Ver1.00)\\Save\\SystemData.sav"));

    EXPECT_TRUE(okm::wolf_path::unrewrite_save_path_w(
        cfg, L"\\\\?\\D:\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami", mapped));
    EXPECT_EQ(mapped, std::wstring(L"\\\\?\\D:\\Downloads\\藍華絢濫(Ver1.00)\\Save"));

    EXPECT_TRUE(okm::wolf_path::unrewrite_save_path_w(
        cfg, L"\\Downloads\\藍華絢濫(Ver1.00)\\Save_Gemikami\\SystemData.sav", mapped));
    EXPECT_EQ(mapped, std::wstring(L"\\Downloads\\藍華絢濫(Ver1.00)\\Save\\SystemData.sav"));

    EXPECT_TRUE(!okm::wolf_path::unrewrite_save_path_w(
        cfg, L"D:\\Downloads\\藍華絢濫(Ver1.00)\\Data\\BasicData.wolf", mapped));
}

} // namespace

int main() {
    test_json_helpers();
    test_aob_scanner();
    test_wolf_save_path();
    if (g_failures > 0) {
        std::fprintf(stderr, "okm_native_tests FAILED (%d assertions)\n", g_failures);
        return 1;
    }
    std::printf("okm_native_tests: ALL TESTS PASSED\n");
    return 0;
}
