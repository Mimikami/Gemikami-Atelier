add_library(okm_krkr_hook SHARED
    src/hook_krkr.cpp
)

target_link_libraries(okm_krkr_hook PRIVATE
    okm_common
    "${OKM_RUNTIME_LIB}"
)

set_target_properties(okm_krkr_hook PROPERTIES
    OUTPUT_NAME "okm_krkr_hook"
    PREFIX ""
)
