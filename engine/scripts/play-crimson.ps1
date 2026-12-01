# Starts the title in Series X mode with this branch's current settings.
#
#   .\scripts\play-crimson.ps1 -Game 'D:\Games\MyDump'
#
# -Game        your own dump: the folder with game_scarlett_master.exe (or that file itself).
#              Remembered in game-folder.txt next to the repository's README, so later starts need no -Game.
# -Build       diag (default: the build all measurements are of) or release
# -Crimson     another crimson.exe than target\<Build>\crimson.exe
# -Cache       shader and pipeline caches (default: %LOCALAPPDATA%\crimson\cache). A first run fills them
#              and is slow; faces can be missing in that first run and are right from the second.
# -Data        saves (default: %LOCALAPPDATA%\crimson\data)
# -RayTracing  the title's own ray tracing (CRIMSON_BVH_BUILDER=1): better light, much slower. Off by default.
# -AutoStart   presses through the start screens by itself, for a fresh start with no save
# -NoProbeRays the base's picture with ray tracing off: bushes, trees and palms glow violet. By default the
#              title's light probes are activated and every ray misses, as with an empty ray-tracing
#              structure (no cost measured); the first start after a change of this re-translates shaders.
# -Hooks       with the memory hooks: faster, but they can show a few small textures with old contents for a
#              moment. Off by default until that is fixed.
# -NoPrecompile  skip the step below
# -OnlyPrecompile  do the step below and stop, without starting the game
# -More        other settings, last word: -More @{ CRIMSON_LOG = 'warn' }
#
# Before the game starts, the game's shaders are translated ahead (crimson.exe shaders <shaders.rpf>) whenever
# that is needed: on the first start, after a new build of crimson.exe, and after a change of a setting that
# changes the translation (-RayTracing, -NoProbeRays). It takes a few minutes and is remembered in the cache
# folder, so later starts go straight to the game. Without it the first session translates while playing:
# slow, and faces can be drawn wrong for that session.
#
# Run it from a normal window, not as administrator.
param(
    [string]$Game = '',
    [ValidateSet('diag', 'release')][string]$Build = 'diag',
    [Alias('Victory')][string]$Crimson = '',
    [string]$Cache = '',
    [string]$Data = '',
    [switch]$RayTracing,
    [switch]$AutoStart,
    [switch]$NoProbeRays,
    [switch]$ProbeRays,
    [switch]$Hooks,
    [switch]$NoHooks,
    [switch]$NoPrecompile,
    [switch]$OnlyPrecompile,
    [hashtable]$More = @{}
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$remembered = Join-Path $root 'game-folder.txt'

if (-not $Game -and (Test-Path -LiteralPath $remembered)) { $Game = (Get-Content -LiteralPath $remembered -TotalCount 1) }
if (-not $Game) { throw "Say where your dump is: .\scripts\play-crimson.ps1 -Game 'D:\Games\MyDump'" }
$Game = $Game.Trim().Trim('"')
if ((Test-Path -LiteralPath $Game -PathType Leaf) -and $Game.EndsWith('.exe')) { $Game = Split-Path -Parent $Game }
$exe = Join-Path $Game 'game_scarlett_master.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "No game_scarlett_master.exe in $Game. -Game is the folder of your dump." }
Set-Content -LiteralPath $remembered -Value $Game -Encoding utf8

if (-not $Crimson) { $Crimson = Join-Path $root "target\$Build\crimson.exe" }
if (-not (Test-Path -LiteralPath $Crimson -PathType Leaf)) {
    throw "No $Crimson. Build it first: cargo build --profile diag -p crimson --features diagnostics --locked"
}
function Set-CrimsonDirectory($Value, $Current, $Former) {
    if ($Value) { return $Value }
    $Path = Join-Path $env:LOCALAPPDATA $Current
    $OldPath = Join-Path $env:LOCALAPPDATA $Former
    if (-not (Test-Path -LiteralPath $Path) -and (Test-Path -LiteralPath $OldPath -PathType Container)) {
        return $OldPath
    }
    return $Path
}
$Cache = Set-CrimsonDirectory $Cache 'crimson\cache' 'victory-scarlett\cache'
$Data = Set-CrimsonDirectory $Data 'crimson\data' 'victory-scarlett\data'
New-Item -ItemType Directory -Force -Path $Cache, $Data | Out-Null

# Settings left in this window by an earlier start go: only what is below counts.
Get-ChildItem Env: | Where-Object { $_.Name -like 'CRIMSON_*' -or $_.Name -like 'VICTORY_*' } | ForEach-Object { Remove-Item "Env:$($_.Name)" }

$set = [ordered]@{
    CRIMSON_GAME_DIR  = $Game
    CRIMSON_CACHE_DIR = $Cache
    CRIMSON_DATA_DIR  = $Data
}
foreach ($line in (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'crimson-defaults.env'))) {
    if ($line -and -not $line.StartsWith('#')) {
        $key, $value = $line -split '=', 2
        $set[$key] = $value
    }
}
if ($Hooks -and -not $NoHooks) {
    # The memory hooks
    $set.CRIMSON_GPU_ONLY = '1'; $set.CRIMSON_KNOWN_WRITES = '1'
}
if ($NoProbeRays) { $set.Remove('CRIMSON_PROBE_RAYS') }
if ($RayTracing) { $set.CRIMSON_BVH_BUILDER = '1' }
if ($AutoStart) {
    $set.CRIMSON_AUTO_INPUT = 'd>=15,rep(A,1,d<10),w3,d>=20,w1,rep(A,1,d>=35),w1.5,Down,w7,Down,w0.6,A,w1.5,A,w0.7,Down,w0.5,A,w0.7,Down,w0.5,A'
}
foreach ($k in $More.Keys) {
    $setting = $k -replace '^VICTORY_', 'CRIMSON_'
    $set[$setting] = [string]$More[$k]
}
foreach ($k in $set.Keys) { Set-Item -Path "Env:$k" -Value $set[$k] }

# Shaders translated ahead, when needed: the mark holds what the translations depend on that this script knows of
# (the build and the settings that change the translation).
$rpf = Join-Path $Game 'shaders.rpf'
$mark = Join-Path $Cache 'crimson-shaders-ahead.txt'
$built = Get-Item -LiteralPath $Crimson
$stamp = '{0}|{1}|{2}|probe={3}|rays={4}' -f $built.Length, $built.LastWriteTimeUtc.Ticks, $Build, $set['CRIMSON_PROBE_RAYS'], $set['CRIMSON_BVH_BUILDER']
$have = if (Test-Path -LiteralPath $mark) { Get-Content -LiteralPath $mark -TotalCount 1 } else { '' }
if (-not $NoPrecompile -and $have -ne $stamp) {
    if (Test-Path -LiteralPath $rpf -PathType Leaf) {
        Write-Host 'Translating the game''s shaders ahead (needed once per build and setting; a few minutes)...'
        & $Crimson shaders $rpf
        if ($LASTEXITCODE -eq 0) {
            Set-Content -LiteralPath $mark -Value $stamp -Encoding utf8
        } else {
            Write-Warning 'Translating ahead failed; the shaders will be translated while playing instead.'
        }
    } else {
        Write-Warning "No shaders.rpf in ${Game}: the shaders will be translated while playing."
    }
}
if ($OnlyPrecompile) { exit 0 }

Write-Host ("Series X mode, {0} build, ray tracing {1}, memory hooks {2}" -f $Build, $(if ($RayTracing) { 'on' } else { 'off' }), $(if ($Hooks -and -not $NoHooks) { 'on' } else { 'off' }))
Write-Host "Cache: $Cache"
Write-Host "Saves: $Data"
& $Crimson run $exe --execute
exit $LASTEXITCODE
