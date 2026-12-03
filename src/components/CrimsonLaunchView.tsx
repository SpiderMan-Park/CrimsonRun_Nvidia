import { open } from "@tauri-apps/plugin-dialog";
import Ellipsis from "lucide-solid/icons/ellipsis";
import Save from "lucide-solid/icons/save";
import SlidersHorizontal from "lucide-solid/icons/sliders-horizontal";
import { createEffect, createMemo, createResource, createSignal, For, Show } from "solid-js";
import { api, errorText, fileUrl } from "../lib/api";
import { translate, type Message } from "../lib/i18n";
import { crimsonModeLabel, crimsonTextureLabel, recommendedCrimsonOptions, rememberCrimsonMode, rememberedCrimsonMode, crimsonImageLabel, crimsonPlanLabel } from "../lib/crimsonLaunch";
import { importCrimson, openCrimsonPage, launch, setDialog, stop, store, verify } from "../lib/store";
import type { Game, CrimsonMode, CrimsonStatus } from "../lib/types";
import { FolderInput, FolderOpen, Monitor, Play, RefreshCw, ScanSearch, Square, TriangleAlert } from "./icons";
import { FadeImage } from "./GameArt";
import { Button, IconButton } from "./ui/Button";
import { Spinner } from "./ui/Spinner";
import { Menu } from "./ui/Menu";
import { CrimsonLaunchOptionsDialog } from "./CrimsonLaunchOptionsDialog";

const reasons: Record<CrimsonStatus["reason"], Message> = {
  incomplete: "Some hardware details are missing. A conservative preset is selected.",
  smallGpu: "Below 10 GB of VRAM, Series S leaves more space for the scene.",
  budget: "Windows has limited the dedicated video memory budget.",
  hostLimit: "Processor count or installed memory limits this preset.",
  memoryPressure: "Available RAM or remaining commit is low. Close other apps and recheck.",
  displaySize: "The selected output fits this display.",
  midRange: "The current memory budget and processor support a 1080p target.",
  ampleResources: "The display and available memory suit dynamic 1440p.",
  measured: "The last comparable scene met the frame time target.",
  recentSlow: "Recent scene frame times were long. Prefer a lighter preset.",
  recentFailure: "The last comparable run failed after loading began.",
};

const hardwareRequirements: Record<CrimsonStatus["requirements"]["blockers"][number], Message> = {
  avx2: "The CPU does not support AVX2.",
  direct3d12: "No graphics adapter supports Direct3D 12 feature level 12_0.",
  shaderModel66: "The graphics adapter does not support Shader Model 6.6.",
  meshShaders: "The graphics adapter does not support mesh shaders.",
};

const modes = [
  { id: "auto", label: "Automatic" },
  { id: "low", label: "Low" },
  { id: "medium", label: "Medium" },
  { id: "high", label: "High" },
  { id: "custom", label: "Custom" },
] as const;

function gib(bytes: number): string {
  return `${(bytes / 1024 ** 3).toLocaleString(undefined, { maximumFractionDigits: 1 })} GB`;
}

export function CrimsonLaunchView(props: { game: Game | null; hidden: boolean }) {
  const [mode, setMode] = createSignal<CrimsonMode>("auto");
  const [choosing, setChoosing] = createSignal(false);
  const [configuring, setConfiguring] = createSignal(false);
  const [folderError, setFolderError] = createSignal("");
  const gameId = createMemo(() => props.game?.id ?? "");
  function chooseMode(value: CrimsonMode) {
    rememberCrimsonMode(gameId(), value);
    setMode(value);
  }
  createEffect(() => {
    setMode(rememberedCrimsonMode(gameId()));
    setConfiguring(false);
  });
  const [status, { refetch }] = createResource(
    gameId,
    async (id): Promise<{ id: string; value: CrimsonStatus | null; error: string }> => {
      try {
        return { id, value: await api.crimsonStatus(id || null), error: "" };
      } catch (error) {
        return { id, value: null, error: errorText(error) };
      }
    },
  );

  const currentStatus = () => status.latest?.id === gameId() ? status.latest : undefined;
  const details = () => currentStatus()?.value;
  const hardware = () => details()?.hardware;
  const blocked = () => !!details()?.requirements.blockers.length;
  const hardwareNotes = createMemo(() => {
    const status = details();
    if (!status) return [];
    const { blockers, lowVram, lowSystemMemory } = status.requirements;
    if (blockers.length) return blockers.map((requirement) => translate(hardwareRequirements[requirement]));

    const notes: string[] = [];
    if (lowVram) {
      const memory = gib(status.hardware.gpu?.dedicatedBytes ?? 0);
      notes.push(translate("Dedicated VRAM is {memory}. At least 8 GB is recommended.", { memory }));
    }
    if (lowSystemMemory) {
      const memory = gib(status.hardware.memoryBytes);
      notes.push(translate("System memory is {memory}. 32 GB is recommended.", { memory }));
    }
    return notes;
  });
  const libraryBanner = () => fileUrl(props.game?.artwork.banner ?? props.game?.artwork.cover);
  const installBanner = () => fileUrl(details()?.banner);
  const choices = () => modes;
  const highPreset = () => mode() === "high" || (mode() === "auto" && details()?.recommendedMode === "high");
  const saved = () => props.game?.crimsonLaunchOptions;
  const customReady = () => {
    const options = saved();
    const data = details();
    return !!options && !!data?.customOptionsAvailable && !options.mfgUnlocker
      && options.frameGeneration <= data.frameGenerationLimit;
  };
  const selectedOptions = () => {
    const data = details();
    if (!data) return undefined;
    const id = mode();
    switch (id) {
      case "low": case "medium": case "high": return data.presets[id];
      case "custom": return saved();
      case "auto": return recommendedCrimsonOptions(data);
    }
  };
  createEffect(() => {
    if (details() && (!choices().some(({ id }) => id === mode()) || (mode() === "custom" && !customReady()))) chooseMode("auto");
  });
  const starting = () => !!store.launching[gameId()];
  const running = () => !!store.running[gameId()];
  const busy = () => starting() || running();
  const progress = () => store.crimsonStartup[gameId()];
  const playing = () => running() && (!progress() || progress()?.stage === "rendering");
  const liveOptions = () => playing() ? progress()?.plannedOptions ?? selectedOptions() : selectedOptions();
  let wasRunning = false;
  createEffect(() => {
    const active = running();
    if (wasRunning && !active) void refetch();
    wasRunning = active;
  });
  const ready = () => !!details()?.executable && !details()?.missingGameFiles.length;
  const canPlay = () => ready() && !blocked() && !busy() && !status.loading && !choosing() && !configuring()
    && !!gameId() && (mode() !== "custom" || customReady());

  async function chooseFolder() {
    if (choosing() || busy()) return;
    setChoosing(true);
    setFolderError("");
    try {
      const folder = await open({
        title: translate("Select the Crimson game folder"),
        directory: true,
        multiple: false,
        defaultPath: props.game?.installDir,
      });
      if (typeof folder !== "string") return;
      const previous = gameId();
      await importCrimson(folder);
      if (gameId() === previous) void refetch();
    } catch (error) {
      setFolderError(errorText(error));
    } finally {
      setChoosing(false);
    }
  }

  async function openFolder(id: string) {
    try {
      await api.reveal(id, "folder");
    } catch (error) {
      setFolderError(errorText(error));
    }
  }

  function play() {
    if (canPlay()) void launch(gameId(), { crimsonMode: mode() });
  }

  return (
    <div class="crimson-page" hidden={props.hidden}>
      <div class="crimson-backdrop" aria-hidden="true">
        <Show when={libraryBanner() ?? installBanner()} keyed>
          {(src) => (
            <FadeImage
              src={src}
              class="crimson-backdrop-image"
              fallback={
                <Show when={installBanner() !== src ? installBanner() : undefined} keyed>
                  {(fallback) => <FadeImage src={fallback} class="crimson-backdrop-image" />}
                </Show>
              }
            />
          )}
        </Show>
      </div>
      <div class="crimson-launch">
        <header class="crimson-hero">
          <div class="crimson-hero-copy">
            <p class="crimson-engine-label">Crimson</p>
            <h1>Grand Theft Auto VI</h1>
            <Show when={ready() && !blocked() && liveOptions()}>
              {(options) => (
                <p class="crimson-active-plan">
                  <Show when={mode() === "auto"}>{translate("Automatic")}{" · "}</Show>
                  {crimsonModeLabel(mode() === "auto" ? details()?.recommendedMode ?? "auto" : mode())}{" · "}
                  {crimsonPlanLabel(options())}
                </p>
              )}
            </Show>
          </div>
          <div class="crimson-hero-actions">
            <Show when={props.game} fallback={
              <Button data-crimson-folder variant="primary" size="lg" icon={<FolderInput />} loading={choosing()} onClick={() => void chooseFolder()}>
                {translate("Choose game folder")}
              </Button>
            }>
              <Show when={playing()} fallback={
                <Show when={details() && !ready() && !busy()} fallback={
                  <button
                    type="button"
                    class="play-btn"
                    data-crimson-play
                    disabled={!canPlay()}
                    onClick={play}
                    aria-keyshortcuts="Control+Enter"
                    aria-describedby={hardwareNotes().length ? "crimson-hardware-notice" : undefined}
                    title="Ctrl + Enter"
                  >
                    <Play class="play-icon" />
                    {translate("Launch game")}
                  </button>
                }>
                  <Button variant="primary" size="lg" onClick={() => {
                    const id = gameId();
                    setDialog({ type: "crimsonFiles", id });
                    void verify(id, "quick");
                  }}>{translate("Quick check")}</Button>
                </Show>
              }>
                <span class="crimson-running" role="status"><span class="play-pulse" />{translate("Playing")}</span>
                <Button variant="secondary" icon={<Square />} onClick={() => void stop(gameId())}>{translate("Stop")}</Button>
              </Show>
            </Show>
          </div>
        </header>

        <Show when={hardwareNotes().length > 0}>
          <section
            id="crimson-hardware-notice"
            class="crimson-alert crimson-hardware-notice"
            data-blocked={blocked() || undefined}
            role={blocked() ? "alert" : "status"}
          >
            <TriangleAlert aria-hidden="true" />
            <div>
              <strong>{translate(blocked() ? "This PC cannot play this build." : "This PC may have trouble running the game.")}</strong>
              <p>{hardwareNotes().join(" ")}</p>
            </div>
          </section>
        </Show>

        <Show when={folderError() || currentStatus()?.error}>
          <p class="crimson-alert" role="alert"><TriangleAlert />{folderError() || currentStatus()?.error}</p>
        </Show>
        <Show when={props.game && details()}>
          {(data) => (
            <Show when={!ready()}>
              <p class="crimson-alert" role="alert">
                <TriangleAlert />
                <span>
                  {data().executable
                    ? translate("Missing game files: {files}", { files: data().missingGameFiles.join(", ") })
                    : translate("Crimson was not found in that folder.")}
                </span>
              </p>
            </Show>
          )}
        </Show>

        <Show when={props.game} keyed>
          {(game) => (
            <section class="crimson-installation" aria-label={translate("Game folder")}>
              <div class="crimson-installation-directory">
                <FolderOpen aria-hidden="true" />
                <div>
                  <strong>{translate("Game folder")}</strong>
                  <span data-crimson-path title={game.installDir}>{game.installDir}</span>
                </div>
              </div>
              <div class="crimson-installation-actions">
                <Button data-crimson-folder size="sm" disabled={busy()} loading={choosing()} onClick={() => void chooseFolder()}>
                  {translate("Change folder")}
                </Button>
                <Button size="sm" icon={<Save />} onClick={() => setDialog({ type: "saves", id: game.id, manage: true })}>
                  {translate("Save settings")}
                </Button>
                <Show when={!props.hidden}>
                  <Menu
                    items={() => [
                      { label: translate("Open folder"), icon: <FolderOpen />, onSelect: () => void openFolder(game.id) },
                      { label: translate("Check game files"), icon: <ScanSearch />, disabled: busy(), onSelect: () => setDialog({ type: "crimsonFiles", id: game.id }) },
                    ]}
                    trigger={(trigger) => <IconButton {...trigger} label={translate("Game actions")} size="sm"><Ellipsis /></IconButton>}
                  />
                </Show>
              </div>
            </section>
          )}
        </Show>

        <div class="crimson-grid">
          <section class="crimson-section" aria-labelledby="crimson-configuration">
            <header class="crimson-section-head">
              <h2 id="crimson-configuration">{translate("Launch configuration")}</h2>
              <Show when={props.game && details()}>
                <Button size="sm" icon={<SlidersHorizontal />} disabled={busy() || !details()?.customOptionsAvailable}
                  title={details()?.customOptionsAvailable ? undefined : translate("Custom configurations require the Crimson bundled with this launcher.")}
                  onClick={() => setConfiguring(true)}>
                  {translate("Game settings")}
                </Button>
              </Show>
            </header>
            <Show when={details()} fallback={
              <p class="crimson-empty-note">
                {translate("Detecting hardware…")}
              </p>
            }>
              {(data) => (
                <>
                  <fieldset class="crimson-switch" data-custom={true}
                    aria-label={translate("Launch configuration")} disabled={blocked() || busy() || status.loading}>
                    <For each={choices()}>
                      {(option) => (
                        <label
                          title={option.id === "custom" && !customReady()
                            ? translate("Save a compatible custom configuration under Launch options.")
                            : undefined}
                        >
                          <input
                            type="radio"
                            name="crimson-graphics-mode"
                            value={option.id}
                            checked={mode() === option.id}
                            disabled={option.id === "custom" && !customReady()}
                            onChange={() => chooseMode(option.id)}
                          />
                          <span>{translate(option.label)}</span>
                        </label>
                      )}
                    </For>
                  </fieldset>
                  <Show when={data().lastGood}>
                    {(previous) => (
                      <div class="crimson-recover">
                        <Button size="sm" variant="ghost" disabled={starting() || running() || status.loading} onClick={() => chooseMode(previous().mode)}>{translate("Restore last successful configuration")}</Button>
                        <span>{new Date(previous().at * 1000).toLocaleString()}</span>
                      </div>
                    )}
                  </Show>
                  <Show when={selectedOptions()}>
                    {(options) => (
                      <>
                        <div class="crimson-recommendation">
                          <div class="crimson-preset-line">
                            <strong>{crimsonModeLabel(mode() === "auto" ? data().recommendedMode : mode())} · {translate(options().console === "seriesS" ? "Series S" : "Series X")}</strong>
                            <span>{translate("Recommended")} · {crimsonModeLabel(data().recommendedMode)}</span>
                          </div>
                          <p>{translate(reasons[data().reason])}</p>
                        </div>
                        <dl class="crimson-profile-specs">
                          <div><dt>{translate("Textures")}</dt><dd>{crimsonTextureLabel(options(), highPreset())}</dd></div>
                          <div>
                            <dt>{translate("Image processing")}</dt>
                            <dd>{crimsonImageLabel(options())}</dd>
                          </div>
                          <div>
                            <dt>{translate("Configured frame generation")}</dt>
                            <dd>{options().frameGeneration > 1
                              ? translate("NVIDIA {count}× after warm-up", { count: options().frameGeneration })
                              : translate("Off")}</dd>
                          </div>
                          <div>
                            <dt>{translate("Render frame rate limit")}</dt>
                            <dd>{options().frameRateLimit ? options().frameRateLimit + " FPS" : translate("Unlimited")}</dd>
                          </div>
                        </dl>
                        <Show when={props.game}>
                          <div class="crimson-launch-links">
                            <button type="button" onClick={() => openCrimsonPage("diagnostics")}>{translate("Prepare shaders & pipelines")} ›</button>
                            <button type="button" onClick={() => openCrimsonPage("keyboard")}>{translate("Key bindings")} ›</button>
                          </div>
                        </Show>
                        <Show when={!blocked() && options().frameGeneration > 1 && !data().frameGenerationAvailable}>
                          <p class="crimson-runtime-note">{translate("NVIDIA components are prepared on the first launch with frame generation.")}</p>
                        </Show>
                      </>
                    )}
                  </Show>
                  <Show when={!props.hidden && configuring() && data().customOptionsAvailable}>
                    <CrimsonLaunchOptionsDialog
                      gameId={gameId()}
                      initial={selectedOptions() ?? recommendedCrimsonOptions(data())}
                      previous={customReady() ? saved() ?? undefined : undefined}
                      custom={mode() === "custom"}
                      highPreset={highPreset()}
                      recommended={recommendedCrimsonOptions(data())}
                      hardware={data()}
                      onUse={(custom) => {
                        if (custom) chooseMode("custom");
                        void refetch();
                        setConfiguring(false);
                      }}
                      onClose={() => setConfiguring(false)}
                    />
                  </Show>
                </>
              )}
            </Show>
          </section>

          <section class="crimson-section" aria-labelledby="crimson-hardware">
            <header class="crimson-section-head">
              <h2 id="crimson-hardware">{translate("Hardware overview")}</h2>
              <IconButton label={translate("Detect hardware again")} size="sm" disabled={status.loading} onClick={() => void refetch()}>
                <RefreshCw />
              </IconButton>
            </header>
            <Show when={hardware()} fallback={
              <p class="crimson-empty-note">
                <Show when={status.loading} fallback={translate("Hardware details are unavailable.")}>
                  <Spinner size={14} />{translate("Detecting hardware…")}
                </Show>
              </p>
            }>
              {(pc) => (
                <dl class="crimson-hardware">
                  <div>
                    <dt>{translate("Graphics card")}</dt>
                    <dd>{pc().gpu?.name ?? translate("Not detected")}</dd>
                    <Show when={pc().gpu?.dedicatedBytes}>
                      {(memory) => <dd class="crimson-hardware-detail">{translate("{memory} dedicated VRAM", { memory: gib(memory()) })}</dd>}
                    </Show>
                    <Show when={pc().gpu?.budgetBytes}>
                      {(n) => <dd class="crimson-hardware-detail">{translate("Windows budget {memory}", {memory: gib(n())})}</dd>}
                    </Show>
                  </div>
                  <div>
                    <dt>{translate("Processor")}</dt>
                    <dd>{pc().cpuName ?? translate("Not detected")}</dd>
                    <Show when={pc().logicalCores}>
                      <dd class="crimson-hardware-detail">{translate("{count} logical processors", { count: pc().logicalCores })}</dd>
                    </Show>
                  </div>
                  <div>
                    <dt>{translate("System memory")}</dt>
                    <dd>{pc().memoryBytes ? gib(pc().memoryBytes) : translate("Not detected")}</dd>
                    <Show when={pc().availableBytes}>{(n) => <dd class="crimson-hardware-detail">{translate("Available {memory}", { memory: gib(n()) })}</dd>}</Show>
                    <Show when={pc().commitBytes}>{(n) => <dd class="crimson-hardware-detail">{translate("Commit headroom {memory}", { memory: gib(n()) })}</dd>}</Show>
                  </div>
                  <div>
                    <dt><Monitor />{translate("Display")}</dt>
                    <dd>
                      <Show when={pc().display} fallback={translate("Not detected")}>
                        {(display) => <>{display().width} × {display().height}{display().refreshHz ? ` · ${display().refreshHz} Hz` : ""}</>}
                      </Show>
                    </dd>
                  </div>
                </dl>
              )}
            </Show>
          </section>
        </div>
      </div>
    </div>
  );
}
