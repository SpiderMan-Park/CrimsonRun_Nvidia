# Windows x64. Run with a cached Cargo registry and local node_modules.
$ErrorActionPreference = 'Stop'
function Assert-Success([string]$step) {
    if ($LASTEXITCODE -ne 0) { throw "$step failed (exit $LASTEXITCODE)" }
}
$overrides = @{
    VICTORY_BUILD_NAME = 'Crimson'
    CARGO_PROFILE_DIAG_LTO = 'thin'
    CARGO_PROFILE_DIAG_CODEGEN_UNITS = '8'
    CARGO_PROFILE_RELEASE_LTO = 'thin'
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '8'
}
$old = @{}
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    foreach ($name in $overrides.Keys) {
        $old[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $overrides[$name], 'Process')
    }
    if ((Test-Path -LiteralPath fusion) -or (Test-Path -LiteralPath engine/apps/crimson)) {
        throw "Duplicate engine sources detected."
    }
    Push-Location engine
    try {
        $priorFlags = $env:CARGO_ENCODED_RUSTFLAGS
        try {
            # Do not require a developer machine with the Visual C++ runtime installed.
            $env:CARGO_ENCODED_RUSTFLAGS = '-Ctarget-feature=+crt-static'
            cargo build --offline --locked --profile diag -p victory --features diagnostics
        } finally { $env:CARGO_ENCODED_RUSTFLAGS = $priorFlags }
        Assert-Success 'D3D12 engine'
    } finally { Pop-Location }
    python -X utf8 tools/build_crimson_portable.py
    Assert-Success 'Embed engine'
    & .\node_modules\.bin\tsc.cmd --noEmit
    Assert-Success 'TypeScript'
    & .\node_modules\.bin\vite.cmd build
    Assert-Success 'Web assets'
    cargo build --offline --locked --release -p crimsonrun --features tauri/custom-protocol
    Assert-Success 'Launcher'
    python -X utf8 tools/build_crimson_portable.py --verify-release
    Assert-Success 'Verify release'
    Get-FileHash -Algorithm SHA256 -LiteralPath target/release/crimsonrun.exe
} finally {
    foreach ($name in $old.Keys) {
        if ($null -eq $old[$name]) {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
        } else {
            [Environment]::SetEnvironmentVariable($name, $old[$name], 'Process')
        }
    }
    Pop-Location
}
