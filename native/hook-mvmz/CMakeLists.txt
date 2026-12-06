add_library(okm_mvmz_hook SHARED
    src/hook_mvmz.cpp
)

target_link_libraries(okm_mvmz_hook PRIVATE
    okm_common
    "${OKM_RUNTIME_LIB}"
)

set_target_properties(okm_mvmz_hook PROPERTIES
    OUTPUT_NAME "okm_mvmz_hook"
    PREFIX ""
)
