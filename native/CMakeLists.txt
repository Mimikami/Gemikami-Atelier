cmake_minimum_required(VERSION 3.24)
project(OpenKamiModNative LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(OKM_RUNTIME_INCLUDE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../crates/okm-hook-runtime/include")

if(NOT DEFINED OKM_ARCH OR OKM_ARCH STREQUAL "")
    if(CMAKE_SIZEOF_VOID_P EQUAL 4)
        set(OKM_ARCH "x86")
    else()
        set(OKM_ARCH "x64")
    endif()
endif()
string(TOLOWER "${OKM_ARCH}" OKM_ARCH_LOWER)

if(OKM_ARCH_LOWER STREQUAL "x86")
    if(NOT CMAKE_SIZEOF_VOID_P EQUAL 4)
        message(FATAL_ERROR "OKM_ARCH=x86 requires a 32-bit MSVC toolchain (run vcvarsamd64_x86.bat before cmake)")
    endif()
    set(OKM_DEFAULT_RUNTIME_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../target/i686-pc-windows-msvc/release/okm_hook_runtime.lib")
elseif(OKM_ARCH_LOWER STREQUAL "x64")
    if(NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
        message(FATAL_ERROR "OKM_ARCH=x64 requires a 64-bit MSVC toolchain (run vcvars64.bat before cmake)")
    endif()
    set(OKM_DEFAULT_RUNTIME_LIB "${CMAKE_CURRENT_SOURCE_DIR}/../target/release/okm_hook_runtime.lib")
else()
    message(FATAL_ERROR "Unsupported OKM_ARCH='${OKM_ARCH}'. Expected 'x64' or 'x86'.")
endif()

if(NOT DEFINED OKM_RUNTIME_LIB OR OKM_RUNTIME_LIB STREQUAL "")
    set(OKM_RUNTIME_LIB "${OKM_DEFAULT_RUNTIME_LIB}")
endif()
if(NOT EXISTS "${OKM_RUNTIME_LIB}")
    message(FATAL_ERROR "okm_hook_runtime static library not found at '${OKM_RUNTIME_LIB}'. Build okm-hook-runtime for ${OKM_ARCH_LOWER} first.")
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

include(CTest)
if(BUILD_TESTING)
    add_executable(okm_native_tests
        tests/okm_native_tests.cpp
    )
    target_include_directories(okm_native_tests PRIVATE
        "${CMAKE_CURRENT_SOURCE_DIR}/common"
        "${CMAKE_CURRENT_SOURCE_DIR}/hook-wolf/src"
        "${OKM_RUNTIME_INCLUDE_DIR}"
    )
    target_link_libraries(okm_native_tests PRIVATE psapi)
    add_test(NAME okm_native_tests COMMAND okm_native_tests)
endif()
