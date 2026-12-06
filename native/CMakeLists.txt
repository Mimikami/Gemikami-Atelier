cmake_minimum_required(VERSION 3.24)
project(OpenKamiModNative LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(OKM_RUNTIME_INCLUDE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../crates/okm-hook-runtime/include")
if(NOT DEFINED OKM_RUNTIME_LIB)
    set(OKM_RUNTIME_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../target/release/okm_hook_runtime.lib")
endif()

# Vendored MinHook (BSD-2-Clause)
set(MINHOOK_DIR "${CMAKE_CURRENT_SOURCE_DIR}/third_party/minhook")
if(CMAKE_SIZEOF_VOID_P EQUAL 8)
    set(MINHOOK_HDE_SRC "${MINHOOK_DIR}/src/hde/hde64.c")
else()
    set(MINHOOK_HDE_SRC "${MINHOOK_DIR}/src/hde/hde32.c")
endif()

add_library(minhook STATIC
    "${MINHOOK_DIR}/src/buffer.c"
    "${MINHOOK_DIR}/src/hook.c"
    "${MINHOOK_DIR}/src/trampoline.c"
    "${MINHOOK_HDE_SRC}"
)
target_include_directories(minhook PUBLIC "${MINHOOK_DIR}/include")

add_library(okm_common INTERFACE)
target_include_directories(okm_common INTERFACE
    "${CMAKE_CURRENT_SOURCE_DIR}/common"
    "${OKM_RUNTIME_INCLUDE_DIR}"
)
target_link_libraries(okm_common INTERFACE
    minhook
    ws2_32
    userenv
    bcrypt
    ntdll
    advapi32
    synchronization
)

add_subdirectory(hook-mvmz)
add_subdirectory(hook-wolf)
add_subdirectory(hook-renpy)
add_subdirectory(hook-krkr)
add_subdirectory(hook-srpg)
