param(
    [switch]$Release
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$CargoFlags = @("--workspace", "--offline")
$ProfileDir = "debug"
if ($Release) {
    $CargoFlags += "--release"
    $ProfileDir = "release"
}

Write-Host "[1/5] Building Vue 3 frontend..."
pnpm --dir "$Root\frontend" run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/5] Building x64 Rust workspace ($ProfileDir)..."
cargo build @CargoFlags
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/5] Building x64 C++20 native hooks..."
$RuntimeLib64 = Join-Path $Root "target\$ProfileDir\okm_hook_runtime.lib"
cmake -S "$Root\native" -B "$Root\native\build-x64" -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DCMAKE_TRY_COMPILE_CONFIGURATION=Release "-DCMAKE_CXX_FLAGS_DEBUG=/Z7 /Ob0 /Od /RTC1" "-DOKM_RUNTIME_LIB=$RuntimeLib64"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cmake --build "$Root\native\build-x64"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/5] Staging dual-arch artifacts..."
$Stage = Join-Path $Root "dist-desktop"
New-Item -ItemType Directory -Force -Path "$Stage\hooks", "$Stage\agents\mvmz", "$Stage\agents\tyrano", "$Stage\agents\renpy", "$Stage\agents\krkr", "$Stage\agents\srpg", "$Stage\signatures\wolf" | Out-Null

# x64 artifacts
Copy-Item -Force "$Root\target\$ProfileDir\gemikami-atelier.exe" "$Stage\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\target\$ProfileDir\okm-injector.exe" "$Stage\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\target\$ProfileDir\okm_proxy_dll.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\target\$ProfileDir\okm_hook_runtime.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\target\$ProfileDir\okm_hook_rgss.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\native\build-x64\hook-mvmz\okm_mvmz_hook.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\native\build-x64\hook-wolf\okm_wolf_hook.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\native\build-x64\hook-renpy\okm_renpy_hook.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\native\build-x64\hook-krkr\okm_krkr_hook.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue
Copy-Item -Force "$Root\native\build-x64\hook-srpg\okm_srpg_hook.dll" "$Stage\hooks\" -ErrorAction SilentlyContinue

# x86 artifacts (if built via vcvarsamd64_x86 + --target i686-pc-windows-msvc)
$X86Target = Join-Path $Root "target\i686-pc-windows-msvc\$ProfileDir"
if (Test-Path "$X86Target\okm-injector.exe") {
    Copy-Item -Force "$X86Target\okm-injector.exe" "$Stage\okm-injector-x86.exe"
}
if (Test-Path "$X86Target\okm_proxy_dll.dll") {
    Copy-Item -Force "$X86Target\okm_proxy_dll.dll" "$Stage\hooks\okm_proxy_dll_x86.dll"
}
if (Test-Path "$X86Target\okm_hook_rgss.dll") {
    Copy-Item -Force "$X86Target\okm_hook_rgss.dll" "$Stage\hooks\okm_hook_rgss_x86.dll"
}
if (Test-Path "$Root\native\build-x86\hook-mvmz\okm_mvmz_hook.dll") {
    Copy-Item -Force "$Root\native\build-x86\hook-mvmz\okm_mvmz_hook.dll" "$Stage\hooks\okm_mvmz_hook_x86.dll"
}
if (Test-Path "$Root\native\build-x86\hook-wolf\okm_wolf_hook.dll") {
    Copy-Item -Force "$Root\native\build-x86\hook-wolf\okm_wolf_hook.dll" "$Stage\hooks\okm_wolf_hook_x86.dll"
}
if (Test-Path "$Root\native\build-x86\hook-renpy\okm_renpy_hook.dll") {
    Copy-Item -Force "$Root\native\build-x86\hook-renpy\okm_renpy_hook.dll" "$Stage\hooks\okm_renpy_hook_x86.dll"
}
if (Test-Path "$Root\native\build-x86\hook-krkr\okm_krkr_hook.dll") {
    Copy-Item -Force "$Root\native\build-x86\hook-krkr\okm_krkr_hook.dll" "$Stage\hooks\okm_krkr_hook_x86.dll"
}
if (Test-Path "$Root\native\build-x86\hook-srpg\okm_srpg_hook.dll") {
    Copy-Item -Force "$Root\native\build-x86\hook-srpg\okm_srpg_hook.dll" "$Stage\hooks\okm_srpg_hook_x86.dll"
}

Copy-Item -Force "$Root\agents\mvmz\mvmz-agent.js" "$Stage\agents\mvmz\"
Copy-Item -Force "$Root\agents\tyrano\tyrano-agent.js" "$Stage\agents\tyrano\"
Copy-Item -Force "$Root\agents\renpy\renpy_agent.py" "$Stage\agents\renpy\"
Copy-Item -Force "$Root\agents\krkr\krkr-agent.tjs" "$Stage\agents\krkr\"
Copy-Item -Force "$Root\agents\srpg\srpg-agent.js" "$Stage\agents\srpg\"
Copy-Item -Force "$Root\signatures\wolf\*.json" "$Stage\signatures\wolf\"

Write-Host "[5/5] Done. Artifacts staged at $Stage"
