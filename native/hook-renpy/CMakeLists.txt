add_library(okm_renpy_hook SHARED
    src/hook_renpy.cpp
)

target_link_libraries(okm_renpy_hook PRIVATE
    okm_common
    "${OKM_RUNTIME_LIB}"
    psapi
)

set_target_properties(okm_renpy_hook PROPERTIES
    OUTPUT_NAME "okm_renpy_hook"
    PREFIX ""
)
