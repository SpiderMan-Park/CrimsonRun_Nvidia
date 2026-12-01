# Starts the title with the settings this fork is played with (README.md, "How to run it").
#   scripts\play.ps1 -Exe <path of your own copy's executable>
# -Safe         without the newer, faster ways (the first thing to try when something is wrong)
# -RayTracing   the title's own ray-traced indirect light: lit interiors, about a third slower
# -Build        target\diag (the default, the build all measurements are of) or target\release
# -More         other settings: -More @{CRIMSON_PANEL='1'}
# Run it from a normal window, not as administrator: the driver then keeps its shader cache elsewhere.
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$Safe,
    [switch]$RayTracing,
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [hashtable]$More = @{}
)
$settings = @{
    CRIMSON_TEXTURE_NO_WAIT = '1'; CRIMSON_RELAY = '2'; CRIMSON_WIDE_BACK = '1'; CRIMSON_CARD_REHASH_RUNS = '1'
    CRIMSON_JOIN_COPIES = '1'; CRIMSON_INDIRECT_WINDOW = '1'; CRIMSON_RELAY_COPY = '1'; CRIMSON_CARD_STEPS = '2'
    CRIMSON_INDIRECT_BATCH = '2'; CRIMSON_MAP_THREADS = '1'; CRIMSON_TITLE_PRIORITIES = '0'; CRIMSON_CARD_AWAKE = '1'
    CRIMSON_SHOW_AFTER = '1'; CRIMSON_AMBIENT = '0.8'; CRIMSON_D3D12_DRED = 'faults'; CRIMSON_SKIP_PIPELINES = 'none'
}
if ($Safe) {
    $settings.CRIMSON_UNDER_WIDE = '0'; $settings.CRIMSON_LAND_ECHO = '0'
} else {
    $settings.CRIMSON_THIN = '1'; $settings.CRIMSON_JOIN_PARTS = '8'; $settings.CRIMSON_UPLOAD_AHEAD = '1'
}
if ($RayTracing) { $settings.CRIMSON_BVH_BUILDER = '1' }
foreach ($k in $More.Keys) { $settings[$k] = $More[$k] }

$crimson = Join-Path $PSScriptRoot "..\target\$Build\crimson.exe"
if (-not (Test-Path $crimson)) { Write-Host "No $crimson. Build it first (README.md)."; return }
if (-not (Test-Path $Exe)) { Write-Host "No $Exe."; return }
# (Other settings left over in this window go; where your files are stays.)
$paths = 'CRIMSON_CONFIG', 'CRIMSON_GAME_DIR', 'CRIMSON_CACHE_DIR', 'CRIMSON_DATA_DIR'
Get-ChildItem Env:CRIMSON_* | Where-Object { $_.Name -notin $paths } | ForEach-Object { Remove-Item "Env:$($_.Name)" }
foreach ($k in $settings.Keys) { Set-Item "Env:$k" $settings[$k] }
$Exe = (Resolve-Path $Exe).Path
Push-Location (Join-Path $PSScriptRoot '..')   # crimson.toml is looked for here
try { & $crimson run $Exe --execute } finally { Pop-Location }
