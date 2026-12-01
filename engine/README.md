# Crimson

## How to start the game (the short version)

You need your own dump of the game: a folder that has `game_scarlett_master.exe` in it. **This repository contains
no game files, code or assets.**

1. **Install the tools once:** [Rust](https://rustup.rs) and the Visual Studio C++ build tools with a Windows SDK.
2. **Build once.** Open PowerShell in this folder and run:

   ```powershell
   cargo build --profile diag -p crimson --features diagnostics --locked
   ```

3. **Start the game.** Drag your game folder onto **`Play-Crimson.cmd`**.
   After the first time, just double-click `Play-Crimson.cmd`: it remembers the folder.

That is all. `Play-Crimson.cmd` sets every setting this branch runs with, in Series X mode. The first start
takes a few extra minutes while it prepares the game's shaders (see below); after that it starts straight away.

For the integrated standalone launch, copy the built EXE beside `game_scarlett_master.exe` and double-click it.
The NVIDIA Streamline files go in `crimson-nvidia-fg-runtime\Streamline` beside the EXE. The launcher uses
Series S with these files present, keeps the title's FidelityFX upscaler and requests up to 4x frame generation
after a 70-second 3D warmup. The window title displays the rate and multiplier reported by Streamline.
RTX 40-series cards use 2x frame generation. If the runtime files are missing or frame generation is turned off with
`CRIMSON_FRAME_GEN=1`, the portable launcher uses Series X.
The cache lives in `%LOCALAPPDATA%\crimson\cache`. The launcher uses the existing Crimson save
location and accepts `CRIMSON_DATA_DIR` for an isolated run. Command-line subcommands remain available.

The optimized build uses [Vice-Tay's parallel texture conversion](https://github.com/TaynanGT/Vice-Tay/pull/191)
and [VIctory-NVIDIA's embedded DXBC bounds fix](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/21).
The descriptor pass also uses the [VIctory-DXR change](https://git.gtahub.st/github/maren-halv--VIctory-DXR/commit/7da8eb5ecbb770f6c6e039fa3aa26a34be403bd0)
that keeps a consumed descriptor from enqueuing itself again. Texture refresh waits for title writes by default.

The portable launcher accepts `CRIMSON_TITLE_PREWARM_COUNT=3328` for [Vice-Tay's bounded title buffer prewarm](https://github.com/TaynanGT/Vice-Tay/pull/178).
`CRIMSON_TEXTURE_ROOM_PERCENT=85` uses the [Victory-United texture budget setting](https://git.gtahub.st/github/Fayberr--Victory-United/commit/13da3e30cb4adde64fe6c1269e22021f289df47b).
Set these in the process environment before launching the executable. The upstream tests for the budget used a 12 GB card.

The 27 November update takes [Vice-Tay's single-pass upload layout](https://github.com/TaynanGT/Vice-Tay/pull/286)
and skips sorting upload ranges that are already disjoint and in order. It also applies the
[BC7 channel correction carried by foxhound](https://github.com/readmet3xt-lab/foxhound/commit/9f8838b10960)
so irrelevant rotation bits cannot alter other BC7 modes.

The `warm` command retries pipelines from a failed batch one at a time and remembers recovered ones
for the current driver and translator. Set `CRIMSON_WARM_RETRY=0` to skip these retries.
This is adapted from [ScarlettPort #146](https://github.com/ZigZagBoi1/ScarlettPort/pull/146).
The standalone launcher records recipes in its cache. After a normal session, run
the following from the game folder for a manual full prewarm using the same settings.
The prewarm prepares shaders and recorded host pipelines and exits.

```powershell
.\Crimson-RTX5060.exe --prewarm
```

The launcher also accepts `CRIMSON_WINDOWS_BAR_MB=4096` for the optional
[Resizable BAR memory profile tested by Vice-Tay](https://github.com/TaynanGT/Vice-Tay/pull/278).
The host uses it only when the GPU supports an upload heap.
Set `CRIMSON_WIDE_COPY=1` to try parallel copies of large uploads into host buffers. This adapts
[AnyXboxX's copy experiment](https://github.com/LooperSalty/AnyXboxX/commit/c9c9a64255c4e111dc67ab35e98970115fb922c3)
to the Crimson upload path.
Pipeline compilation wakes only threads waiting for the completed pipeline, adapted from
[CaullenOmdahl's pipeline synchronization change](https://github.com/CaullenOmdahl/Victory/commit/a782ba8fe35160f23e9596a8d16fd67211bf9af4).

The later 27 November build prefers the title's own window and skips a zero-size pseudoconsole when
choosing where to present. It also preserves console lane numbering for numeric shader masks, handles
the full scalar code range and reuses freed title page numbers when the 21-bit range fills.
These fixes are adapted from VIctory-NVIDIA
[#49](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/49),
[#52](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/52),
[#53](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/53) and
[#55](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/55).
[Marvisak/VIctory #3528](https://github.com/Marvisak/VIctory/pull/3528) reduces the DXIL emitted for scalar bit-field masks.
Descriptor slot ranges are returned in batches, adapted from
[CaullenOmdahl's batched release](https://github.com/CaullenOmdahl/Victory/commit/75d72425d7d526b8492069e5b9a937996e191600).
The warm command creates its journal directory on an empty cache, adapted from
[AnyXboxX #507](https://github.com/LooperSalty/AnyXboxX/pull/507).
Set `CRIMSON_SUBMIT_FRAMES=2` to try the deeper present queue from
[Maykzera's RTX 3060 test](https://github.com/Maykzera/victory-rtx3060/commit/af86951a98aa0850a3178d5c17e7e6f13c0cf8d2).
The standalone default is one queued present. A deeper queue can increase input latency.

The 28 November build gives the water tile generator a paired wave on 32-lane GPUs, following the
[same-scene boat test and tile-generator fix in Vice-Tay #208](https://github.com/TaynanGT/Vice-Tay/pull/208#issuecomment-7221629580).
The paired path also follows the RDNA 2 rules for permuting lanes within each half.
Set `CRIMSON_WATER_TILE_PAIRS=0` to compare the previous route.
[Vice-Tay #315](https://github.com/TaynanGT/Vice-Tay/pull/315) supplies the scalar min/max condition-code fix.
[VIctory-NVIDIA #58](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/58) supplies the placed-descriptor
padding fix, while [AnyXboxX #514](https://github.com/LooperSalty/AnyXboxX/pull/514) removes the mutex
from each work claim in the landing pool. New compiler-failure records are scoped to the current driver
and translator, and an unreadable shader book leaves the recipe pending, adapted from
[Vice-Tay #316](https://github.com/TaynanGT/Vice-Tay/pull/316).
Lists reuse staging buffers after their GPU submissions complete, adapted from
[VIctory-NVIDIA #57](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/57).
The standalone keeps up to 128 MiB each of upload and shared buffers. Set
`CRIMSON_UPLOAD_POOL_MB=0` to disable this pool for comparison.

The following update uses [Vice-Tay's BCPack decoder](https://github.com/TaynanGT/Vice-Tay/pull/233)
to unpack textures in strips, with bit-for-bit tests for all six supported formats.
The pipeline cache writes less often while compilation is busy or host memory is under pressure,
following [VIctory-NVIDIA #81](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/81).
Typed buffer views are checked against the GPU's format support, from
[VIctory-NVIDIA #74](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/74).
For Series S with a graphics memory budget up to 8 GiB, render target reserve follows the observed peak.
`CRIMSON_CARD_ROOM_FOR_TARGETS_MB` can still set a fixed reserve.
This adapts [VIctory-NVIDIA #76](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/76).
`CRIMSON_WARM_SECONDS` also stops the optional shader warm-up before new files are read, following
[ScarlettPort #200](https://github.com/ZigZagBoi1/ScarlettPort/pull/200).
The standalone reuses a completed shader scan when the archive, translator settings and GPU driver match,
using [ScarlettPort's fingerprint approach](https://github.com/ZigZagBoi1/ScarlettPort/commit/65501cee0602b260cbfa20964d3aa561ccc79150).

`crimson warm` records completion only when the driver made a host pipeline. Earlier untagged results are
checked again, following [VIctory-NVIDIA #89](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/89).
The indirect clamp starts a new batch after the two water tile writers so it sees their new arguments.
`CRIMSON_WATER_TILE_BATCH_CUT=0` lets the same scene be compared with the earlier batching behavior.
This follows [the water tile patch and checkpoint test](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/45#issuecomment-7225125148).
With ray tracing enabled, the builder reserves low addresses early and waits until the next frame after an
arena allocation fails. `CRIMSON_LOW_EARLY_MB=0` disables early reservation. [VIctory-NVIDIA #88](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/88).
A console wave split into two host waves reads the upper mask dword for lanes 32–63 even when the
halves do not exchange data. This adapts [VIctory-NVIDIA #108](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/108)
and covers a root mask combined with EXEC before a select.

Indexed textures whose memory is also mapped at another address keep a low-frequency refresh check
while that mapping exists, following [vilocity b0d0e285](https://github.com/voidopcode/vilocity/commit/b0d0e2851e6906076dbfd4e433afd9bf5cf3b287).
Use `CRIMSON_LATE_TEXTURE_RECHECK=0` for the earlier finite schedule.
The GPU work planner retains waits for pending writes to a placed copy's CPU source
([VIctory-NVIDIA #117](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/117)).
Buffer refresh and copy-back reuse the existing aligned AVX2 comparison
([VIctory-NVIDIA #145](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/145)).
On 32-lane hosts, four looped atomics in the recorded cloud tile shader keep the shared-memory
fence without waiting for the whole group, following [foxhound 9f8838b](https://github.com/readmet3xt-lab/foxhound/commit/9f8838b10960c6d5a28bacd5499e7f4384c8c54b)
and [the RTX 5080 comparison](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/104#issuecomment-7226464792).
`CRIMSON_CLOUD_TILE_ATOMICS=0` restores the earlier translation for comparison.

On D3D12 devices that allow fully typed format casting, texture SRVs keep the requested
sRGB or linear interpretation, following [Vice-Tay 84e6476](https://github.com/TaynanGT/Vice-Tay/commit/84e6476505cfe9c5140655c261060ca197acd6e1).
The recorded depth-processing shader uses separate group-shared slots for each static
half-wave exchange, following [VIctory-NVIDIA #246](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/246).
`CRIMSON_HBO_EXCHANGE_SLOTS=0` restores the shared exchange storage for comparison.

The opening's head blend-shape pipeline queues as soon as the title creates it.
Pending head-map dispatches share a two-second deadline before they resume polling
for the compiled pipeline. Set `CRIMSON_HEAD_MAP_WAIT=0` to use the ordinary pipeline schedule.
[Vice-Tay #372](https://github.com/TaynanGT/Vice-Tay/pull/372)

When GPU submissions are in flight, forced cleanup can use a 15-second interval
while RAM and VRAM have room.
Under memory pressure it returns to 1.5 seconds. Set `CRIMSON_SWEEP_EVERY_MS=1500`
to use the 1.5-second interval throughout.
[VIctory-NVIDIA #340](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/340)

Textures with no mapped title pages can leave the host cache earlier under RAM or
commit pressure, and the empty pools keep fewer blocks. `CRIMSON_HOST_TEXTURE_SWEEP=0`
selects the previous policy. [VIctory-NVIDIA #394](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/394)

Submission preparation indexes shader writes by command list.
[AnyXboxX #554](https://github.com/LooperSalty/AnyXboxX/pull/554)

Texture layout validation rejects multisampled block-compressed textures.
[VIctory-NVIDIA #386](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/386)

The submerged transmission shader uses the wave-wide shared-memory path on a
32-lane GPU. [Foxhound #16](https://github.com/readmet3xt-lab/foxhound/pull/16)

`CRIMSON_BVH_INPUT_SKIP=1` is an experiment for play with the ray-tracing
structure builder disabled. It skips the measured set of inputs to that builder.
[ScarlettPort #399](https://github.com/ZigZagBoi1/ScarlettPort/pull/399)

`CRIMSON_CODE_TABLE_AFTER=1` opts into smaller shader constant tables.
The default uses the original tables after a Series X slowdown was reported.
The two settings use separate shader cache entries.
[VIctory-NVIDIA #550 follow-up](https://github.com/trustno1-coder/VIctory-NVIDIA/commit/1ae101b44f866ff6083ad0ba7e13c52cb4f0cb61)

Good to know:

- **Shaders are prepared ahead.** Before the game starts, the launcher translates all of the game's
  shaders once (`crimson.exe shaders <your game folder>\shaders.rpf`). You will see a console window counting
  for a few minutes. It happens only when it is needed:
  - on the first start,
  - after the standalone's translator or GPU driver changes, or after rebuilding `crimson.exe` for the script,
  - after you change a setting that changes the shaders (`-RayTracing`, `-NoProbeRays`).

  The standalone records it in `shaders/.crimson-portable-precompile`. The PowerShell launcher records it in
  `crimson-shaders-ahead.txt`. Without
  this step the game would translate shaders while you play: slow, with objects missing and faces drawn wrong
  for that session. To run only this step: `.\scripts\play-crimson.ps1 -OnlyPrecompile`. To skip it:
  `-NoPrecompile`. To force it again, delete `crimson-shaders-ahead.txt` from the cache folder
  (`%LOCALAPPDATA%\crimson\cache` unless you chose another).
- **The first session still stutters a little** while the graphics driver builds its own pipelines; later
  sessions are smoother.
- The standalone launcher's contextual PC keycaps follow the active control preset and preview.
  F2 captures the mouse for look and buttons. Press F2, Esc or P again, or switch windows to release it.
  The supported title switches driving and flight automatically. F6 and F7 are manual mode switches only
  for the compatibility adapter used by other title builds. The supported build uses the title's seat
  lookup from VIctory-NVIDIA and sends W/S as the controller's throttle and brake in the driver's seat.
  `CRIMSON_PC_PROMPTS=0` disables the PC artwork
  while leaving the supported title's input active.

  | Situation | Keys |
  | --- | --- |
  | On foot | WASD move, Shift run, Space jump/climb, Ctrl crouch/rest, E interact, F enter, tap Q for cover, R melee, G detonate, mouse aim/fire |
  | Aiming | Right mouse button aim, left mouse button fire, mouse wheel or brackets zoom, Left Arrow switch shoulders, T quick swap, middle mouse button precision aim, G quick throw when available |
  | Melee | Right mouse button lock on/strafe, left mouse button grapple, R melee attack, Space block/dodge |
  | Car or boat | W/S throttle and brake/reverse, A/D steer, Space handbrake where available, E horn or boost, H lights, X duck, Left/Right Arrow for turn signals, F exit, left mouse button fires, hold Q for the vehicle menu |
  | Aircraft | W/S throttle, A/D yaw, numpad 4/6 roll and 8/5 pitch, G landing gear, F exit, Space or the right mouse button fires, comma for the radio, hold Q for the vehicle menu |
  | Bicycle | W pedal, Caps Lock sprint, S brake, A/D steer, Space hop, E bell, F dismount, Q for the Classic preset's separate front brake |
  | Swimming | WASD move, Shift swim faster, Space dive, S plus Shift surface, right mouse button strafe, left mouse button fire, R melee |
  | Parachute | F or the left mouse button opens the parachute, F detaches under the canopy, WASD steer, Q/E brake left/right, left mouse button fires where available, hold comma for the radio menu |
  | General | Mouse or IJKL look, C look behind, M map or V camera according to the View setting, tap Z for objectives, hold Z for navigation, hold Left Alt for the partner menu, Up Arrow for the phone |
  | Settings | Page Up/Page Down change tabs, arrows navigate or change the preset, Enter selects, Backspace returns, Esc or P pauses, C pauses the preview, R restores the current defaults, Y restores all defaults |

  Hold Ctrl to rest, or tap it to crouch. Tap Tab to holster and hold it for the loadout.
  Where the radio controls are available, use comma to toggle the radio and hold Q for the radio menu.
  Under the canopy, use comma for both radio gestures so Q can stay on the left brake.
  The game decides which actions are available in each scene. Enable Num Lock for the aircraft's numpad keys.
  Crimson reads optional overrides from `bindings.ini` beside the game at startup. Separate alternate
  keys with commas. The first key is shown for actions with alternatives. `Sensitivity=1.0` sets the mouse scale.
  The key-name parser comes from [ItsMK1's VIctory MnK patch](https://github.com/ItsMK1/VIctory-MnK-patches/blob/727b819526d0ece0380228012ce552570584ced3/cool-fox.patch).
  Set `CRIMSON_KBM_LAYOUT=legacy` for the original keyboard layout, `CRIMSON_MOUSE_SENS` to scale
  mouse sensitivity, or `CRIMSON_MOUSE_INVERT_Y=1` to invert the vertical axis.
- On 32-lane GPUs the Crimson preset omits the two tiled transmission-volumetric passes that can
  leave flickering dark rectangles on the water. This can give the sea a darker, bluer colour.
  Relaunch with `CRIMSON_WATER_LIGHT=1` to restore the original water lighting.
  [VIctory-NVIDIA boat test](https://git.gtahub.st/github/trustno1-coder--VIctory-NVIDIA/commit/35c156087e43cf637f922e7264833f1ad69a353d)
  and [Flamingo boat test](https://github.com/realblastex/flamingo/commit/d56f7b0442).
- **Do not use `Play-Crimson-Pareto.cmd`** for this: that is the base's launcher, with Series S and other settings.
- For a portable graphics comparison, run the same EXE with `--render-baseline`, then `--render-test`.
  Both use Series X with frame generation off. The second runs the title's BVH and ray-tracing shaders.
  Use the same save, camera and display settings for both. The placed BVH address and node return
  rules follow [VIctory-NVIDIA #403](https://github.com/trustno1-coder/VIctory-NVIDIA/pull/403).
- The script launcher can also enable the title's ray tracing from PowerShell:

  ```powershell
  .\scripts\play-crimson.ps1 -RayTracing
  ```

- **The violet glow on bushes, trees and palms** that the base shows with ray tracing off is gone by default
  (`-NoProbeRays` brings the base's picture back). The first start after this update re-translates shaders.
- **More speed:** `.\scripts\play-crimson.ps1 -Hooks` turns the memory hooks on (about 10-15 ms a frame less in
  the opening scenes). They are off by default: they can show a few small textures with old contents for a moment.
- More options are listed at the top of `scripts\play-crimson.ps1` (other cache or save folders, a release build,
  automatic start-screen presses, any single setting through `-More`).

## What this is

This branch is codec-d/cool_fox at `f4b48ad` (itself avatarmanz/VIctory-7900XTX `0a43566` plus six commits) with the
work of a local fork ("Crimson") ported onto it. Target PC: Ryzen 7 9800X3D, 32 GB RAM, RTX 4080 SUPER 16 GB,
2560x1440, Series X mode. Goal: a stable 30 frames a second with no loss of picture. It is not there yet.

## Measured (6-minute opening route, diagnostics build, ray tracing off, hooks off)

| | cool_fox as it was (floor) | this branch, current settings |
|---|---|---|
| ms per frame, 1,000-2,500 draws | 50-55 | 34-35 |
| ms per frame, 2,500-4,000 draws | 50-53 | 38-41 |
| ms per frame, over 4,000 draws | 59-66 | 46-49 |
| frames over 1.5x the usual | 7-8 % | 0.8 % |
| 5-second periods with a frame over 500 ms | 18-21 | 3 |
| frames drawn in the 6 minutes | 4,400-5,900 | 8,300-9,400 |
| texture copies made again in the first 4 minutes | about 6.4 GB | under 15 MB |
| memory commit, peak | 37 GB | 33 GB |

Heavier hand-played scenes (a prison yard at 5,500-8,600 draws, the open world) run at about 48-62 ms a frame
(16-21 fps). Identical runs on the test PC differ by 13-18 ms a frame at the same draw count, so single-run frame
times prove little; the memory, re-upload and freeze figures and each switch's own counter line are what is solid.

Where the time goes now (ray tracing off): the graphics card is mostly idle. One thread of the layer, the one that
hands each frame's work to the card, is busy for the whole frame (32-44 ms: buffer refreshes 12-14, copies in the
card's memory 7-8, other list steps about 6, write-watch asks about 4).

## The settings `Play-Crimson.cmd` uses

The PowerShell launcher and the double-click executable share the defaults in
`scripts/crimson-defaults.env`.

- Indoor diffuse lighting uses the one-bounce estimate at strength 0.8 when the title's ray tracing is off.
- The keep-the-card-busy loop is off (`CRIMSON_CARD_AWAKE=0`), reducing idle GPU work in menus.
- `CRIMSON_LEVELS_ON_DEMAND=0`: textures keep only the levels their views show. cool_fox's launcher set it to 1,
  which made every texture keep its whole chain on the card. Off: re-uploads near zero, about 4 GB less commit,
  fewer freezes. This was the largest single gain.
- The memory hooks, only with `-Hooks` (see "The memory hooks" below).
- `CRIMSON_POOL_DISCARD=1`, `CRIMSON_FILL_TITLE=1`, `CRIMSON_PARTIAL_DELTA=1`, `CRIMSON_BAKE_DELTA=1`,
  `CRIMSON_MAP_LOCK_FINE=1`, `CRIMSON_POOL_CAP=1`: unused pool pages given back under low RAM, no read waits for
  fills, unchanged texture levels not uploaded again, the mapping lock taken per range, the texture pool capped.
- `CRIMSON_TABLE_MEMO=1`: a descriptor-table entry made ready earlier in a command list is not made ready again
  (81 % of about 54,000 entries a frame; verified against the full path). `CRIMSON_LIST_ALIAS_EXACT=1`: a texture
  read through a view in another format follows its source's writes within a list (the base read a stale copy once
  a frame in the title's lighting filter). `CRIMSON_LIST_HOLD=1`: a view copied into a new table is held once
  per list, not once per slot.
- Picture waits: `CRIMSON_BAKE_TEXTURES_MS=10000` (the title's character bake waits up to 10 s for its textures;
  1.5 s by default: faces and skin came out wrong in some runs) and `CRIMSON_PIPELINE_WAIT_MS=500` (a draw waits
  for a pipeline still being made instead of being dropped after 20 ms).

- `CRIMSON_SOFT_VIEWS=copies` (the freeze fix): the views made by the title's batch page-mapping copies are
  kept in the layer's books and mapped only if something touches them (the title's CPU never did in 6 minutes).
  Tens of thousands of map and unmap system calls a second are spared at loads: long frames 2.7 % -> 0.8 %,
  5-second periods with a freeze 10-12 -> 3. Its check mode (`=verify`) found no differing page.
- `CRIMSON_SAMPLERS_MADE=1`: pipelines with static samplers are not loaded from the saved pipeline library, where
  they could sample through another run's samplers (wrong light or faces in some runs only). They are compiled
  each run instead. `CRIMSON_TABLE_NAMED_ONLY=1`: a new descriptor table gets only the slots its program can read
  (about 27,000 slots a frame less; check mode found none missing). `CRIMSON_QUEUE_MARKS=1`: texture-queue notes
  that change nothing leave its lock alone (about 14,000 a frame).

## What was added to cool_fox

Always on:
- Unattended runs: `CRIMSON_AUTO_INPUT` (a script of pad presses keyed on draws per frame, to pass the start
  screens), a window caption with fps, ms and draws, `CRIMSON_FRAME_LOG` (per-frame breakdown by thread, long frames
  listed with their cause), `CRIMSON_HANG_WATCH_S`, `CRIMSON_PRESENT_SKIP` for runs with the display off.
- Picture: 16-bit float values moved through unsigned-integer views (`CRIMSON_HALF_VIEWS`, `CRIMSON_D16_BITS`; fixes
  frozen facial animation and a blurred disc in cutscenes), a NaN guard on colour exports (`CRIMSON_NAN_GUARD`),
  early depth, pipelines made for the render-target formats actually bound (`CRIMSON_TARGET_VARIANTS`), an alias copy
  after an upload earlier in the same list, views keep the title's minimum LOD. 26 compute programs the base refused
  now translate (hair shadow masks, water volumetrics, particle emits, decals).
- Meters (diagnostics builds): uploads by cause, read waits by reason, mapping-lock readers, memory housekeeping,
  texture detail, the game's chunk pool, page kinds by the title's own table, per-pass GPU times
  (`CRIMSON_PASS_TIMES=1`, `=2` serial), list calls and draw set-up by part (`CRIMSON_LIST_CALLS=1`).

Switches, off by default (the base's behaviour is kept unless a run showed a gain); the ones in the launcher are
described above. Others:
- `CRIMSON_PAGE_POOL=1`: textures on pages of reserved resources (about 1.2 GB less texture memory, no frame cost).
  Its page mover `CRIMSON_PAGE_MIGRATE` loses the device on the test card and must stay off (`tools/docs/fox-port-V.md`).
- `CRIMSON_STAGING_REST_MS`, `CRIMSON_STAGING_PACK`, `CRIMSON_SEND_SPARE_MB`, `CRIMSON_WINDOW_KB`,
  `CRIMSON_WINDOW_TAILS`, `CRIMSON_HOLDERS`: memory trims; about 1-2 GB less commit, not in the launcher.
- `CRIMSON_CLEAN_STAMP`, `CRIMSON_ASK_KEPT_EARLY`, `CRIMSON_FILL_FROM_PLACED`, `CRIMSON_SIGNATURE_LOCAL`,
  `CRIMSON_BIND_SAME`, `CRIMSON_LIST_BATCH`, `CRIMSON_FAULT_NOTE_ONCE`, `CRIMSON_BASE_REUSE`, `CRIMSON_MAP_DEFER`,
  `CRIMSON_REMAP_SAME`, `CRIMSON_CHUNK_FINAL`, `CRIMSON_BIND_FILTER`, `CRIMSON_HOIST_LOADS` and more: built, exact,
  no gain shown (or a loss: `CRIMSON_LIST_BATCH`), or untested. `tools/docs` says which.
- Tried and rejected on this base: `CRIMSON_THIN=1` (no gain here, twice the long frames), `CRIMSON_WINDOWS_BAR_MB`
  (game memory in VRAM through Resizable BAR: no gain while the card is idle, 1.4 GB of VRAM), a release build
  without diagnostics (no faster), `CRIMSON_DISPLAY_MODE=2560x1440` (the title still builds its 4K targets),
  `CRIMSON_SHADER_LOOP_LIMIT=1024` (black faces), `CRIMSON_BVH_COUNT32` (breaks ray tracing), `CRIMSON_UNMAP_EXACT`,
  `CRIMSON_TEXTURE_RAM_CAPS=0`, `CRIMSON_VRAM_RAW_PCT`.

## The memory hooks: what they are and how they work

The console title keeps textures, vertex data and constants in memory that it writes itself, and the layer keeps
a copy of every range on the PC's card. Each frame the layer must know which pages the title wrote since the
copy was taken. Without hooks it asks about all of them: Windows write-watch on some regions and read-only
"guard" pages (a write faults once, is noted, and the page opens) on the rest. That asking and re-arming is a
large part of the layer's CPU time. The hooks use what the title itself tells us to ask less. Both are off by
default (`-Hooks` turns them on) and both are source in this repository; nothing of the title's is included,
they only name addresses inside the user's own copy of the program and check a few bytes there before attaching.

**`CRIMSON_GPU_ONLY`** (`crates/crimson-hle/src/modules/pagekinds.rs`, `crates/crimson-gpu/src/pagekinds.rs`).
The title keeps its own table of what each 64 KiB page is mapped for: the CPU, the card, or both. The hook
attaches to the title's page-mapping call, reads that table, and keeps a journal of every event that can change
a card-only page: our own DirectStorage writes into it, mapping changes, a texture level allocation, a block
entering or leaving the rule. A range lying wholly on card-only pages is then answered from the journal: no
write-watch ask, no guard, no fault. `=verify` tracks as before and counts every write the rule would have
missed; with `=1` a safety net compares texture copies and counts stale ones.
State: not safe yet. 6-minute runs still find 4-11 small textures (8-12 KiB) drawn with old contents. The
title maps such a page at a second address and writes through that view; taking blocks off the rule at the
moment a second view is mapped did not close it. Until both counts are 0 it stays off.

**`CRIMSON_KNOWN_WRITES`** (`crates/crimson-hle/src/lockhook.rs`, `crates/crimson-gpu/src/knownwrites.rs`).
The hook attaches to the title's buffer lock and unlock calls, so the layer learns the windows in which the
title writes a buffer; with the layer's own writes (landings, copy steps, copy-backs) that is a ledger of
"written, by a known event". A page covered by events and not marked since its copy was taken is not asked
about at all. First form: 300-400 MB a frame spared, but it drew stale data in streaming regions, where the
title remaps pages through the card's view and no lock call tells us. With the rule narrowed to what is safe it
spares 1.7 MB a frame. Retired: kept in the source, off, not worth turning on.

How the two compose when both are on, per refresh of a buffer copy: pages the ledger covers are spared first;
of the rest, runs wholly on card-only pages are answered from the journal; everything else goes to write-watch
and guards as without hooks. Every journal note also marks the ledger, so neither can spare a page the other
calls written. `tools/docs/fox-merge-hooks.md` has the full composition and the always-on additions;
`tools/docs/pc-like-memory.md` the wider plan they belong to.

Related, not a hook: **`CRIMSON_SOFT_VIEWS=copies`** (in the launcher) uses the same knowledge the other way
round. The views the title's batch page-mapping copies create for the card are never read by its CPU, so they
are kept in the layer's books and mapped only on a touch (a fault maps the view and retries).

## Everything done on this branch, in order

1. **Base and measuring.** Moved from the older tree (branch `crimson`) to cool_fox; unattended runs with a
   watchdog, scripted start-screen input, frame logs by thread, a fixed 6-minute route and a floor to compare
   against, so every change is one run against a known base instead of an A/B pair.
2. **Texture memory.** `CRIMSON_LEVELS_ON_DEMAND=0` (the base launcher kept every texture's whole chain):
   re-uploads 6.4 GB -> under 15 MB, about 4 GB less commit. Bake and partial deltas, pool cap, pool discard
   under low RAM, fills that do not wait for reads, the mapping lock per range.
3. **Draw set-up.** Table memo (81 % of entries not rebuilt), list hold, named-only table slots, texture-queue
   marks. Tried without gain: same-bind filter, list batching, cross-frame table reuse, `CRIMSON_THIN`.
4. **Submitting thread.** Refresh split meters; exact stale-refresh path; one guard pass per submission and a
   "hot block" rest (both measured and dropped: no gain); card copies from a touched list (no gain shown).
   Found: two thirds of the guard time is waiting for one lock, and the title's threads wait on it too
   (7-20 ms a frame summed). A lock change was written locally but is NOT in this branch: its stress test
   counted missed writes on the unchanged path as well, which is not understood yet.
5. **Freezes.** Cause found by elimination (not our locks, page faults, protection changes or address-space
   queries): the title's page-mapping copies, one map and unmap per 64 KiB page, slow under memory pressure.
   Memory trims did not help; `CRIMSON_SOFT_VIEWS=copies` did (freeze periods 10-12 -> 3 in 6 minutes).
   A page mover for the texture pool lost the device four times and is parked.
6. **Picture.** Violet vegetation with ray tracing off (`CRIMSON_PROBE_RAYS`); a stale alias read in the
   lighting filter (`CRIMSON_LIST_ALIAS_EXACT`); a stale material-class plane (`CRIMSON_PLANE_NOW`); bakes and
   pipelines waited for; static-sampler pipelines kept out of the pipeline library (`CRIMSON_SAMPLERS_MADE`);
   a use-after-free crash in a meter; a shader-cache key that missed new translator switches. NaN sources
   traced to two compute passes: both translate as the console computes them, the open question is their inputs.
7. **Ray tracing.** Works with `-RayTracing` but costs about 84 ms of card time a frame; parked until 30 fps
   holds without it.
8. **Hooks.** See above: one retired, one not yet safe.
9. **Other forks read for ideas** (source only, nothing of theirs built or run): cool_fox-willy, two NVIDIA
   forks, foxhound. Notes in `tools/docs/*-review.md`.

Still open: 30 fps in heavy scenes (20-21 fps in the prison, lower when driving), the guards' lock, the title's
own mapping calls, lingering purple patches, meshes stretching for a moment, the hooks.

## Known problems

- Fixed by default: the violet glow on bushes, trees and palms and the bright blue awnings with ray tracing off.
  The base leaves out the title's probe-activation program, and the light probes then keep whatever their
  memory held. `CRIMSON_PROBE_RAYS=1` (set by the launcher) runs it and answers every ray test as for an empty
  structure, so each ray ends with the title's own miss result; no cost measured.
- Purple patches can linger for a few seconds in some scenes; magenta or blue streaks, shiny skin or a dark band
  across the eyes appear on characters in some runs. Candidates and evidence: `tools/docs/shading-gaps-audit.md`
  (a material-class depth plane was read before it was current, once a frame: fixed by `CRIMSON_PLANE_NOW=1`,
  set by the launcher; two compute passes make NaNs: ambient occlusion and a far-depth downsample, being traced).
- Freezes at scene loads are much rarer with `CRIMSON_SOFT_VIEWS=copies` (in the launcher), not gone: the
  title's own direct mapping calls still map every page, and all of it gets slower when free RAM falls under
  about 3 GB (the title and the layer commit 31-34 GB). Close other programs before playing on a 32 GB PC.
  `tools/docs/freeze-analysis.md`.
- The memory hooks (`-Hooks`) can draw a few small textures with old contents until their own check catches it
  (4-11 in a 6-minute run; the title writes the pages through a second view). Off by default until fixed.
- Heavy scenes sit at 16-21 fps, and driving in the open world drops lower (50-90 ms a frame at 9-12 thousand
  draws): there the title's five recording threads are the limit, each bind costing about 22 us in the layer.
  On lighter scenes the layer's submitting thread is the limit (`CRIMSON_REFRESH_STALE=1` is verified exact but
  gains no time yet).
- Meshes can stretch for a second or two in busy scenes (cause not found).
- Ray tracing (`-RayTracing`) is off by default: sharper and better lit, but the card then needs about 84 ms a
  frame (`tools/docs/rt-parked-T.md`).
- Texture pop-in remains, less than before; the card reaches 14-15 GB of 16 in long sessions.
- Started without the launcher (or with `-NoPrecompile`) on an empty shader cache, a first run can show missing
  or black faces; the launcher's prepare-ahead step avoids that.
- In Series X mode the title always renders at 2560x1440 and upscales to 3840x2160 itself.
- Two pipeline creation methods are not implemented (the title falls back to ordinary containers).
- Fixed since the last state: a crash (a use after free in a meter thread that runs with the hooks).

## Where things are

- `Play-Crimson.cmd`, `scripts/play-crimson.ps1`: the launcher.
- `tools/docs/picture-settings-checklist.md`: every picture setting against another cool_fox build's.
- `tools/`: the measuring scripts (`run-auto-coolfox.sh`: hands-off run with watchdog; `run-compare.sh`,
  `run-freezes.sh`, `run-focus.sh`), notes (`tools/docs`: what was measured, tried and rejected; `fox-port-*.md` list
  every ported switch; `cool-fox-willy-review.md` and `left-out-audit.md`: a settings audit and what the layer
  leaves out or approximates), `tools/baseline-coolfox/README.md` (the floor and how to compare against it).
- The older Crimson tree (soldsawn/crimson-nvidia-8gb base) is on branch `crimson`.

The base's own README follows.

---

# Crimson on an RX 7900 XTX

## Run the codec_d Windows build

Download and extract the Windows x64 ZIP from the [private releases](https://github.com/codec-d/cool_fox/releases/latest). Open PowerShell in the extracted folder and point the launcher at your own complete Xbox dump.

```powershell
$env:CRIMSON_GAME_DIR = 'D:\Games\MyDump'
.\Play-Crimson-Pareto.cmd pareto-residency
```

The launcher selects Series S and the RTX-tested residency settings. It builds its shader cache locally under `%LOCALAPPDATA%\Crimson\cache-pareto`. Set `CRIMSON_CACHE_DIR` to reuse an existing cache outside the checkout. Windows x64, an AVX2 CPU, and a Direct3D 12 GPU with shader model 6.6 and mesh shader support are required.

To build from this checkout, install the pinned Rust toolchain and the MSVC C++ build tools with a Windows SDK, then run `cargo build --release --locked -p crimson`. The same launcher finds `target\release\crimson.exe`. The sections below describe the upstream AMD fork and its separate launcher.

A fork of [VIctory](https://github.com/Marvisak/VIctory), a compatibility layer
that runs an Xbox Series title natively on Windows from files the user supplies.
This one is about **speed on AMD RDNA 3**: the world at 30 frames a second on
one PC, without giving up the picture. It is not there yet.

**This repository contains no game files, code or assets.** You need your own
copy of the game. It is not affiliated with or endorsed by the game's developer
or publisher.

## Upstream AMD measurements (2026-11-25)

Tested on one machine only: Windows 11, Intel i9-12900K, 64 GB RAM, Radeon
RX 7900 XTX, 1440p, the Series X profile.

| | |
|---|---|
| Menus, videos, loading screens | 30 fps |
| Prologue, indoors | 50-75 ms a frame (13-20 fps) |
| First mission with the boat | 46-53 ms (19-22 fps) |
| Street chase with many cars and people | 100-165 ms (6-10 fps), single frames far longer |
| Outdoors on foot, the camp | 60-90 ms |
| Flying | 42-57 ms |
| Longest session so far | 41 minutes, no crash |
| Memory | 40-46 GB of private memory: **64 GB of RAM recommended** |

It started at 280 ms a frame in the same scenes two days earlier.

What is known to be wrong:

- Trees, plants and far buildings flicker outdoors in some places.
- Rooms with little direct light are too dark without `-RayTracing`.
- Textures of what just came into view appear late while the title streams.
- The first run with a new driver or a new build stutters while the driver makes
  pipelines (`victory warm` makes them ahead).
- Recording a frame in the world makes the title's own watchdog end it.

## How to run it

You need Windows 10/11 x64, a CPU with AVX2, a Direct3D 12 GPU with shader
model 6.6 and mesh shaders, Rust (the toolchain is pinned), the MSVC build
tools, and your own dump of the title.

```powershell
git clone https://github.com/avatarmanz/VIctory-7900XTX
cd VIctory-7900XTX
copy victory.example.toml victory.toml      # then set your paths, outside this folder
cargo build --locked --profile diag -p victory --features diagnostics
scripts\play.ps1 -Exe <path of your copy's executable>
```

`scripts\play.ps1 -Safe` leaves out the newest, faster ways; try it first when
something is wrong. `-RayTracing` turns the title's ray-traced indirect light on.

Before the first run, ahead of time (both can be stopped and go on later):

```powershell
target\diag\victory.exe shaders <the shader archives>   # every shader translated, minutes
target\diag\victory.exe warm --used                     # pipelines earlier runs drew with, for a new driver or build
```

Commands, debugging switches and upstream's own description:
[docs/README-fxceless.md](docs/README-fxceless.md). Every `CRIMSON_...` switch is
described in a comment where it is read.

## What is different here

In short; the reasons and the measurements are in [docs/findings.md](docs/findings.md).

- **List calls are written down, not carried out, on the title's threads**
  (`CRIMSON_THIN`): eight threads of ours translate them.
- **Submissions are prepared by a thread of ours and joined**
  (`CRIMSON_ASYNC_SUBMIT`, `CRIMSON_JOIN_PARTS`), with what can be spread over
  threads spread: refreshes, compares (AVX2), descriptor records, landings.
- **What shaders wrote comes back beside the write guards**, by the dwords that
  changed, on a thread of its own (`CRIMSON_RELAY`, `CRIMSON_LAND`).
- **Buffer fills that need bytes still on the card are done on the card**
  (`CRIMSON_CARD_STEPS`) instead of waiting for it.
- **The title's writes are caught more cheaply**: one view opened at a fault,
  blocks that rest, places in the title's code that look before they write.
- **Textures go up on a copy queue of their own** and a slot shows one only after
  its upload ran, which also ended a device loss that came every 15 minutes or so.
- **Boats float**: textures that shaders write and the title's CPU reads go back
  to title memory (from fxceless and Geckomacabre, on by default here).
- **Frame record and replay** with per-pass times and shader variants compared
  turn by turn ([docs/replay.md](docs/replay.md)).

## Credits

This is a tree of other people's work with more on top. The history is kept, and
commits taken from elsewhere name the commit and its author.

- **[VIctory](https://github.com/Marvisak/VIctory)** by Marvisak and its
  contributors: the loader, the runtime services, the Direct3D 12 back end and
  the shader recompiler.
- **[fxceless/victory-fork](https://github.com/fxceless/victory-fork)**: the fork
  this one started from, and the people whose pull requests it carries.
- **[DexNom/Crimson](https://github.com/DexNom/VIctory)**: ray tracing fixes,
  cube gradients, sparse textures.
- **[Belobug/VIctory-Belobug-AMD](https://github.com/Belobug/VIctory-Belobug-AMD)**:
  the ambient light idea, pipeline workers, and work by romainhedouin.
- **[FQY55kai/ZJOU-VICTORY](https://github.com/FQY55kai/ZJOU-VICTORY)**.
- **[myokex/victory-amd](https://github.com/myokex/victory-amd)**: the guard over
  every view of a page (with Spexivus, joroyt and tightfall), and Joshua Odom's
  reads into title memory.
- **Geckomacabre** and **cxy0072019-sketch**: the texture read-back.
- **[XCL](https://github.com/ivall/xcl)** (GPL-2.0-only) was read for how the same
  title behaves under another layer; no code of it is here.
- This fork's changes were made with [Claude Code](https://claude.com/claude-code).

## License

GPL-3.0-or-later, as Crimson. See [LICENSE](LICENSE); the one file that is not
covered is named in [docs/asset-policy.md](docs/asset-policy.md).
