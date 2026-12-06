add_library(okm_srpg_hook SHARED
    src/hook_srpg.cpp
)

target_link_libraries(okm_srpg_hook PRIVATE
    okm_common
    "${OKM_RUNTIME_LIB}"
    ole32
    oleaut32
)

set_target_properties(okm_srpg_hook PROPERTIES
    OUTPUT_NAME "okm_srpg_hook"
    PREFIX ""
)
