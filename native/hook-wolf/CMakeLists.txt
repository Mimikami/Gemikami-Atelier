add_library(okm_wolf_hook SHARED
    src/hook_wolf.cpp
)

target_link_libraries(okm_wolf_hook PRIVATE
    okm_common
    "${OKM_RUNTIME_LIB}"
)

set_target_properties(okm_wolf_hook PROPERTIES
    OUTPUT_NAME "okm_wolf_hook"
    PREFIX ""
)
