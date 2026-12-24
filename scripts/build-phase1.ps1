param(
    [switch]$Release,
    [switch]$Offline,
    [switch]$RequireX86
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

$CargoFlags = @("--workspace")
if ($Offline) {
    $CargoFlags += "--offline"
}
$ProfileDir = "debug"
if ($Release) {
    $CargoFlags += "--release"
    $ProfileDir = "release"
}

$RuntimeCargoFlags = @("-p", "okm-hook-runtime")
if ($Offline) {
    $RuntimeCargoFlags += "--offline"
}
if ($Release) {
    $RuntimeCargoFlags += "--release"
}

Write-Host "[1/6] Building Vue 3 frontend..."
pnpm --dir "$Root\frontend" run build
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[2/6] Building x64 okm-hook-runtime ($ProfileDir)..."
cargo build @RuntimeCargoFlags
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[3/6] Building x64 C++20 native hooks..."
$RuntimeLib64 = Join-Path $Root "target\$ProfileDir\okm_hook_runtime.lib"
cmake -S "$Root\native" -B "$Root\native\build-x64" -G "NMake Makefiles" -DCMAKE_BUILD_TYPE=Release -DCMAKE_TRY_COMPILE_CONFIGURATION=Release "-DCMAKE_CXX_FLAGS_DEBUG=/Z7 /Ob0 /Od /RTC1" "-DOKM_RUNTIME_LIB=$RuntimeLib64"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
cmake --build "$Root\native\build-x64"
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/6] Building x64 Rust workspace ($ProfileDir)..."
cargo build @CargoFlags
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[5/6] Staging dual-arch artifacts..."
$Stage = Join-Path $Root "dist-desktop"
New-Item -ItemType Directory -Force -Path "$Stage\hooks", "$Stage\agents\mvmz", "$Stage\agents\tyrano", "$Stage\agents\renpy", "$Stage\agents\krkr", "$Stage\agents\srpg", "$Stage\signatures\wolf" | Out-Null

function Copy-RequiredArtifact {
    param(
        [Parameter(Mandatory = $true)][string]$Source,
        [Parameter(Mandatory = $true)][string]$Destination,
        [switch]$AllowLocked
    )
    if (-not (Test-Path -LiteralPath $Source)) {
        throw "Required build artifact missing: $Source"
    }
    try {
        Copy-Item -Force -LiteralPath $Source -Destination $Destination -ErrorAction Stop
    } catch [System.IO.IOException] {
        if ($AllowLocked) {
            Write-Warning "Skipped locked artifact '$Destination' ($($_.Exception.Message))."
        } else {
            throw
        }
    }
}

# x64 artifacts
Copy-RequiredArtifact "$Root\target\$ProfileDir\gemikami-atelier.exe" "$Stage\gemikami-atelier.exe" -AllowLocked
Copy-RequiredArtifact "$Root\target\$ProfileDir\okm-injector.exe" "$Stage\okm-injector.exe"
Copy-RequiredArtifact "$Root\target\$ProfileDir\okm_proxy_dll.dll" "$Stage\hooks\okm_proxy_dll.dll"
Copy-RequiredArtifact "$Root\target\$ProfileDir\okm_hook_runtime.dll" "$Stage\hooks\okm_hook_runtime.dll"
Copy-RequiredArtifact "$Root\target\$ProfileDir\okm_hook_rgss.dll" "$Stage\hooks\okm_hook_rgss.dll"
Copy-RequiredArtifact "$Root\native\build-x64\hook-mvmz\okm_mvmz_hook.dll" "$Stage\hooks\okm_mvmz_hook.dll"
Copy-RequiredArtifact "$Root\native\build-x64\hook-wolf\okm_wolf_hook.dll" "$Stage\hooks\okm_wolf_hook.dll"
Copy-RequiredArtifact "$Root\native\build-x64\hook-renpy\okm_renpy_hook.dll" "$Stage\hooks\okm_renpy_hook.dll"
Copy-RequiredArtifact "$Root\native\build-x64\hook-krkr\okm_krkr_hook.dll" "$Stage\hooks\okm_krkr_hook.dll"
Copy-RequiredArtifact "$Root\native\build-x64\hook-srpg\okm_srpg_hook.dll" "$Stage\hooks\okm_srpg_hook.dll"

# x86 artifacts (if built via vcvarsamd64_x86 + --target i686-pc-windows-msvc)
$X86Target = Join-Path $Root "target\i686-pc-windows-msvc\$ProfileDir"
$X86Mappings = @(
    @{ Src = "$X86Target\okm-injector.exe"; Dst = "$Stage\okm-injector-x86.exe" },
    @{ Src = "$X86Target\okm_proxy_dll.dll"; Dst = "$Stage\hooks\okm_proxy_dll_x86.dll" },
    @{ Src = "$X86Target\okm_hook_runtime.dll"; Dst = "$Stage\hooks\okm_hook_runtime_x86.dll" },
    @{ Src = "$X86Target\okm_hook_rgss.dll"; Dst = "$Stage\hooks\okm_hook_rgss_x86.dll" },
    @{ Src = "$Root\native\build-x86\hook-mvmz\okm_mvmz_hook.dll"; Dst = "$Stage\hooks\okm_mvmz_hook_x86.dll" },
    @{ Src = "$Root\native\build-x86\hook-wolf\okm_wolf_hook.dll"; Dst = "$Stage\hooks\okm_wolf_hook_x86.dll" },
    @{ Src = "$Root\native\build-x86\hook-renpy\okm_renpy_hook.dll"; Dst = "$Stage\hooks\okm_renpy_hook_x86.dll" },
    @{ Src = "$Root\native\build-x86\hook-krkr\okm_krkr_hook.dll"; Dst = "$Stage\hooks\okm_krkr_hook_x86.dll" },
    @{ Src = "$Root\native\build-x86\hook-srpg\okm_srpg_hook.dll"; Dst = "$Stage\hooks\okm_srpg_hook_x86.dll" }
)
$MissingX86 = @()
foreach ($entry in $X86Mappings) {
    if (Test-Path -LiteralPath $entry.Src) {
        Copy-Item -Force -LiteralPath $entry.Src -Destination $entry.Dst -ErrorAction Stop
    } else {
        $MissingX86 += $entry.Src
    }
}
if ($MissingX86.Count -gt 0) {
    $msg = "Missing x86 artifacts ($($MissingX86.Count)): $($MissingX86 -join ', '). Build x86 targets in an x86 Native Tools prompt (vcvarsamd64_x86.bat)."
    if ($RequireX86) {
        throw $msg
    } else {
        Write-Warning $msg
    }
}

Copy-Item -Force "$Root\agents\mvmz\mvmz-agent.js" "$Stage\agents\mvmz\"
Copy-Item -Force "$Root\agents\tyrano\tyrano-agent.js" "$Stage\agents\tyrano\"
Copy-Item -Force "$Root\agents\renpy\renpy_agent.py" "$Stage\agents\renpy\"
Copy-Item -Force "$Root\agents\krkr\krkr-agent.tjs" "$Stage\agents\krkr\"
Copy-Item -Force "$Root\agents\srpg\srpg-agent.js" "$Stage\agents\srpg\"
Copy-Item -Force "$Root\signatures\wolf\*.json" "$Stage\signatures\wolf\"

Write-Host "[6/6] Done. Artifacts staged at $Stage"
