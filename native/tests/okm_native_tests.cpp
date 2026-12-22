#include <cstdio>
#include <cstdlib>
#include <string>
#include <vector>

#include "okm_common.hpp"
#include "aob_scanner.hpp"
#include "wolf_save_path.hpp"
#include "wolf_staged_dict.hpp"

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

void test_wolf_staged_dict() {
    okm::wolf_dict::WolfTransDictData active;
    okm::wolf_dict::StagedWolfTransDict staged;
    auto refs = [&]() {
        return okm::wolf_dict::WolfDictRefs{
            active.dict, active.dict_w, active.outputs_w, active.outputs_raw, active.output_sigs
        };
    };
    auto insert_simple = [](okm::wolf_dict::WolfDictRefs& target, const std::string& k, const std::string& v) -> bool {
        if (k.empty() || v.empty()) return false;
        target.dict[k] = v;
        target.outputs_raw.insert(v);
        return true;
    };

    // 1. Seed initial active dictionary (legacy replace:true) including literal control-key names
    //    ("replace", "staged", "commit", "abort", "txId") BEFORE top-level flags (serde_json BTreeMap order).
    auto r0 = okm::wolf_dict::apply_set_entries_params(
        R"({"entries":{"old":"prev","replace":"t1","staged":"t2","commit":"t3","abort":"t4","txId":"fake"},"replace":true})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r0.ok);
    EXPECT_TRUE(!r0.aborted && !r0.staged && !r0.committed);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6));
    EXPECT_EQ(active.dict["old"], std::string("prev"));
    EXPECT_EQ(active.dict["replace"], std::string("t1"));

    // 2. Uninitialized staged continuation (replace:false without active staged tx) must fail & preserve active dict.
    auto r_uninit = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":true,"entries":{"rogue":"bad"},"replace":false,"staged":true,"txId":"tx-orphan"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(!r_uninit.ok);
    EXPECT_TRUE(r_uninit.error.find("not initialized") != std::string::npos);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6));
    EXPECT_EQ(active.dict["old"], std::string("prev"));

    // 3. Multi-batch staged chunk 1 with colliding entry keys ("abort", "replace", "staged", "txId") + abort.
    auto r_st1 = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":false,"entries":{"abort":"中止","replace":"替换","staged":"阶段","txId":"编号"},"replace":true,"staged":true,"txId":"tx-1"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r_st1.ok && r_st1.staged && !r_st1.committed && !r_st1.aborted);
    EXPECT_EQ(r_st1.staged_size, static_cast<size_t>(4));
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6)); // active untouched

    // Wrong txId on continuation must fail and preserve both active & staged.
    auto r_bad_tx = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":true,"entries":{"k2":"v2"},"replace":false,"staged":true,"txId":"tx-wrong"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(!r_bad_tx.ok);
    EXPECT_TRUE(r_bad_tx.error.find("txId mismatch") != std::string::npos);
    EXPECT_TRUE(staged.active);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6));

    // Missing txId when staged tx has txId must also fail.
    auto r_empty_tx = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":true,"entries":{"k2":"v2"},"replace":false,"staged":true})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(!r_empty_tx.ok);
    EXPECT_TRUE(staged.active);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6));

    // Abort clears staged buffer while preserving active dict.
    auto r_abort = okm::wolf_dict::apply_set_entries_params(
        R"({"abort":true,"entries":{},"txId":"tx-1"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r_abort.ok && r_abort.aborted);
    EXPECT_TRUE(!staged.active);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(6));
    EXPECT_EQ(active.dict["old"], std::string("prev"));

    // 4. Full 2-batch staged commit atomically swaps active dict even with colliding keys & escaped braces.
    auto r_c1 = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":false,"entries":{"replace":"替换}","commit":"{提交}"},"replace":true,"staged":true,"txId":"tx-2"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r_c1.ok && r_c1.staged);
    EXPECT_EQ(active.dict["old"], std::string("prev"));

    auto r_c2 = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":true,"entries":{"abort":"\"中止\"","staged":"阶段"},"replace":false,"staged":true,"txId":"tx-2"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r_c2.ok && r_c2.committed && r_c2.did_apply_active);
    EXPECT_TRUE(!staged.active);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(4));
    EXPECT_TRUE(active.dict.find("old") == active.dict.end());
    EXPECT_EQ(active.dict["replace"], std::string("替换}"));
    EXPECT_EQ(active.dict["commit"], std::string("{提交}"));
    EXPECT_EQ(active.dict["abort"], std::string("\"中止\""));
    EXPECT_EQ(active.dict["staged"], std::string("阶段"));

    // 5. Empty dict staged commit clears active dict cleanly.
    auto r_empty_commit = okm::wolf_dict::apply_set_entries_params(
        R"({"commit":true,"entries":{},"replace":true,"staged":true,"txId":"tx-empty"})",
        refs(),
        staged,
        insert_simple
    );
    EXPECT_TRUE(r_empty_commit.ok && r_empty_commit.committed);
    EXPECT_EQ(active.dict.size(), static_cast<size_t>(0));
}

} // namespace

int main() {
    test_json_helpers();
    test_aob_scanner();
    test_wolf_save_path();
    test_wolf_staged_dict();
    if (g_failures > 0) {
        std::fprintf(stderr, "okm_native_tests FAILED (%d assertions)\n", g_failures);
        return 1;
    }
    std::printf("okm_native_tests: ALL TESTS PASSED\n");
    return 0;
}
