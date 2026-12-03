import { createEffect, createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { api, errorText } from "../lib/api";
import { language, translate, translateBackend, type Message } from "../lib/i18n";
import { crimsonModeLabel, crimsonImageLabel, crimsonPlanLabel, selectedCrimsonMode } from "../lib/crimsonLaunch";
import { openCrimsonPage, setDialog, store } from "../lib/store";
import { toast } from "../lib/toast";
import type { Game, CrimsonCacheStatus, CrimsonRun } from "../lib/types";
import { FolderOpen, RefreshCw, ScrollText, TriangleAlert } from "./icons";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";

const stages: Record<CrimsonRun["stage"], Message> = {
  checking: "Checking launch requirements",
  starting: "Starting Crimson",
  preparing: "Preparing shaders",
  loading: "Loading the game",
  rendering: "3D frames detected",
};

const outcomes: Record<CrimsonRun["outcome"], Message> = {
  active: "In progress",
  completed: "Exited normally",
  failed: "Launch or game failed",
  stopped: "Stopped by the launcher",
  interrupted: "Monitoring ended early",
  imported: "Previous Crimson log",
};

function modeLabel(run: CrimsonRun) {
  if (run.options) return [run.mode && crimsonModeLabel(run.mode), crimsonPlanLabel(run.options)].filter(Boolean).join(" · ");
  return run.mode ? crimsonModeLabel(run.mode) : translate("Preset unavailable");
}

function time(value: number) {
  return new Intl.DateTimeFormat(language(), { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", second: "2-digit" })
    .format(new Date(value * 1000));
}

const code = (run: CrimsonRun) => run.exitCode == null ? "" : `0x${(run.exitCode >>> 0).toString(16).padStart(8, "0").toUpperCase()}`;
const fps = (n: number | null) => n == null ? "—" : `${n.toFixed(1)} FPS`;
const ms = (n: number | null) => n == null ? "—" : `${n} ms`;
const vram = (n: number | null) => n == null ? "—" : `${(n / 1024).toFixed(2)} GiB`;
const sampled = (run: CrimsonRun) => run.metrics.frames
  ? translate("{frames} frames over {seconds} s", { frames: run.metrics.frames, seconds: run.metrics.seconds.toFixed(1) })
  : "—";

function generationStatus(run: CrimsonRun): string {
  if (run.metrics.waitingForNativeFps) return translate("Native frames only · waiting for stable frame times");
  const multiplier = run.metrics.frameGenerationMultiplier;
  if (multiplier && multiplier > 1) {
    return translate("Measured {count}× output", { count: multiplier });
  }
  if (run.options?.frameGeneration === 1) return translate("Off");
  if (run.metrics.frameGenerationWarming) {
    return translate(run.outcome === "active" ? "Waiting for steady 3D inputs" : "Ended during frame generation warm-up");
  }
  if (multiplier === 1) return translate("Observed original frames only");
  return "—";
}

const measures: { label: Message; value: (run: CrimsonRun) => string }[] = [
  { label: "Launch configuration", value: modeLabel },
  { label: "Graphics card", value: (r) => r.adapter ?? "—" },
  { label: "Render frame rate", value: (r) => fps(r.metrics.renderFps) },
  { label: "Frame generation status", value: generationStatus },
  { label: "Estimated display frame rate", value: (r) => fps(r.metrics.estimatedDisplayFps) },
  { label: "95th percentile frame time", value: (r) => ms(r.metrics.p95Ms) },
  { label: "Longest frame", value: (r) => ms(r.metrics.maxMs) },
  { label: "Frames over 50 ms", value: (r) => r.metrics.frames ? String(r.metrics.longFrames) : "—" },
  { label: "Sampled peak VRAM", value: (r) => vram(r.metrics.vramMib) },
  { label: "Sample coverage", value: sampled },
];

function prewarmStep(status: CrimsonCacheStatus) {
  const progress = status.progress;
  if (!progress || (status.phase !== "running" && status.phase !== "completed")) return;
  const number = (n: number) => n.toLocaleString(language());
  if (progress.available && progress.available[1] > 0) {
    const [ready, total] = progress.available;
    return translate(status.phase === "completed"
      ? "Precompilation finished · {ready} / {total} host pipelines available"
      : "3/3 · Finishing library preparation · {ready} / {total} host pipelines available",
      { ready: number(ready), total: number(total) });
  }
  if (status.phase !== "running") return;
  const counts = progress.counts;
  switch (progress.stage) {
    case "shaders":
      return counts && counts[1] > 0
        ? translate("1/3 · Preparing shaders · reading file {current} of {total}", { current: number(counts[0]), total: number(counts[1]) })
        : translate("1/3 · Preparing shaders");
    case "archive":
      return translate("1/3 · Reading pipeline descriptions from the game archive");
    case "pipelines":
      if (counts?.[1] === 0) return translate("2/3 · No pipelines to compile this pass");
      return counts
        ? translate("2/3 · Compiling pipelines · {done} / {total} requests processed", { done: number(counts[0]), total: number(counts[1]) })
        : translate("2/3 · Preparing graphics pipelines");
    case "library":
      return counts && counts[1] > 0
        ? translate("3/3 · Writing the local pipeline library · {done} / {total} requests processed", { done: number(counts[0]), total: number(counts[1]) })
        : translate("3/3 · Writing the local pipeline library");
  }
}

function CrimsonCachePanel(props: { gameId: string }) {
  const [status, setStatus] = createSignal<CrimsonCacheStatus>({ phase: "idle", lines: [] });
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const running = () => status().phase === "running";
  const [full, setFull] = createSignal(false);
  const emptyBook = () => status().lines.some((s) => s.toLowerCase().includes("no pipeline records yet"));
  const noUsed = () => !status().full && status().lines.some((s) => s.includes("pipelines known, 0 to warm"));

  const playing = () => !!store.running[props.gameId] || !!store.launching[props.gameId];
  const messages: Record<CrimsonCacheStatus["phase"], Message> = {
    idle: "Prepare recorded pipelines for future launches. The first pass can take a while.",
    running: "Precompiling while the game is closed.",
    completed: "Precompilation finished. See the log for the result.",
    paused: "Precompilation paused. Finished entries are kept.",
    failed: "Precompilation could not finish. See the log for details.",
  };
  const statusMessage = () => {
    const current = status();
    const step = prewarmStep(current);
    if (step) return step;
    if (current.phase === "completed") {
      if (emptyBook()) return translate("Shader pass finished. No pipeline records yet. Play once, then prepare again.");
      if (noUsed()) return translate("No previously used pipelines found. Play a scene or select all known pipelines.");
    }
    return translate(messages[current.phase]);
  };

  let request = 0;
  async function refresh(action?: "start" | "startAll" | "pause") {
    const current = ++request;
    const starting = action === "start" || action === "startAll";
    const previous = status();
    if (action) setBusy(true);
    if (starting) setStatus({ phase: "idle", lines: [] });
    try {
      const game = store.games.find((entry) => entry.id === props.gameId);
      const mode = starting && game ? selectedCrimsonMode(game) : undefined;
      const result = await api.crimsonCache(props.gameId, action, mode);
      if (current === request) {
        if (result.full != null && result.phase !== "idle") setFull(result.full);
        setStatus(result);
        setError("");
      }
    } catch (failure) {
      if (current === request) {
        if (starting) setStatus(previous);
        setError(errorText(failure));
      }
    } finally {
      if (action) setBusy(false);
    }
  }
  onMount(() => void refresh());
  createEffect(() => {
    if (!running() || busy()) return;
    const timer = setInterval(() => { if (!busy()) void refresh(); }, 1200);
    onCleanup(() => clearInterval(timer));
  });

  return (
    <section class="panel crimson-cache-panel">
      <header class="panel-header-inline">
        <h2 class="panel-title">{translate("Prepare shaders & pipelines")}</h2>
        <Button size="sm" loading={busy()} disabled={playing() && !running()}
          onClick={() => void refresh(running() ? "pause" : full() ? "startAll" : "start")}>
          {translate(running() ? "Pause precompilation" : "Precompile graphics cache")}
        </Button>
      </header>
      <div class="crimson-scope">
        <div class="crimson-pages" role="group" aria-label={translate("Pipeline scope")}>
          <button type="button" aria-pressed={!full()} disabled={busy() || running()} onClick={() => setFull(false)}>
            {translate("Previously used · Recommended")}
          </button>
          <button type="button" aria-pressed={full()} disabled={busy() || running()} onClick={() => setFull(true)}>
            {translate("All known pipelines")}
          </button>
        </div>
        <p class="panel-note">{translate("You can prepare the game archive before your first launch. Compatible results are reused.")}</p>
        <p class="panel-note">{translate(full()
          ? "Includes pipelines from the game archive and earlier sessions. This can take hours."
          : "Uses pipelines drawn during earlier sessions. On a first visit, it prepares the game archive.")}</p>
      </div>
      <Show when={status().phase !== "idle"}>
        <p class="panel-note" role="status">{statusMessage()}</p>
      </Show>
      <Show when={status().cachedShaders != null}>
        <p class="panel-note">
          {translate("{count} shaders in the cache", {count: status().cachedShaders ?? 0})}
          <Show when={status().skippedShaders}>
            {" · "}{translate("{count} could not be translated", {count: status().skippedShaders ?? 0})}
          </Show>
        </p>
      </Show>
      <Show when={status().archivePipelines}>{(counts) => (
        <p class="panel-note">{translate("{ready} of {total} archive pipeline descriptions reconstructed", {
          ready: counts()[0], total: counts()[1],
        })}</p>
      )}</Show>
      <Show when={status().options}>{(options) => (
        <p class="panel-note">
          {translate("Launch configuration")} · {translate(options().console === "seriesS" ? "Series S" : "Series X")} · {crimsonImageLabel(options())}
        </p>
      )}</Show>
      <Show when={error()}>{(message) => <p class="crimson-alert" role="alert">{message()}</p>}</Show>
      <Show when={status().lines.length}>
        <details class="crimson-cache-output" open={running()}>
          <summary>{translate("Precompilation log")}</summary>
          <pre class="crimson-live-log" tabIndex={0}>{status().lines.join("\n")}</pre>
        </details>
      </Show>
    </section>
  );
}

export function CrimsonDiagnosticsView(props: { game: Game | null }) {
  const [selected, setSelected] = createSignal("");
  const [first, setFirst] = createSignal("");
  const [second, setSecond] = createSignal("");
  const [history, { refetch }] = createResource(() => props.game?.id ?? "", async (id) => {
    try { return { id, runs: id ? await api.crimsonRuns(id) : [], error: "" }; }
    catch (error) { return { id, runs: [], error: errorText(error) }; }
  });
  const current = () => history.latest?.id === (props.game?.id ?? "") ? history.latest : undefined;
  const runs = () => current()?.runs ?? [];
  const focus = () => runs().find((run) => run.id === selected()) ?? runs()[0];
  const comparable = () => runs().filter((run) => run.outcome !== "active" && run.metrics.frames > 0);
  const newer = () => comparable().find((run) => run.id === first()) ?? comparable()[0];
  const older = () => comparable().find((run) => run.id === second() && run.id !== newer()?.id)
    ?? comparable().find((run) => run.id !== newer()?.id);
  const launchProgress = () => store.crimsonStartup[props.game?.id ?? ""];
  const starting = () => {
    const id = props.game?.id;
    const progress = launchProgress();
    return !!id && !progress?.error && progress?.stage !== "rendering" && (store.launching[id] || !!store.running[id]);
  };

  let startupLog: HTMLPreElement | undefined;
  let followLog = true;
  createEffect(() => {
    props.game?.id;
    followLog = true;
  });
  createEffect(() => {
    if (!launchProgress()?.lines.length || !followLog) return;
    queueMicrotask(() => {
      if (startupLog?.isConnected && followLog) startupLog.scrollTop = startupLog.scrollHeight;
    });
  });

  let active = false;
  createEffect(() => {
    const id = props.game?.id;
    const running = !!id && !!store.running[id];
    if (active && !running) void refetch();
    active = running;
    if (!running) return;
    const timer = setInterval(() => void refetch(), 1800);
    onCleanup(() => clearInterval(timer));
  });

  async function openLog(run: CrimsonRun) {
    try { await api.openCrimsonLog(run.gameId, run.id); }
    catch (error) { toast(translate("Could not open the log"), { tone: "warning", detail: errorText(error) }); }
  }

  async function copy(run: CrimsonRun) {
    const values = [
      `CrimsonRun · ${time(run.at)}`,
      `${translate(outcomes[run.outcome])} · ${translate(stages[run.stage])}`,
      ...measures.map((item) => `${translate(item.label)} · ${item.value(run)}`),
      code(run),
      run.error ? translateBackend(run.error) : "",
    ].filter(Boolean);
    try {
      await navigator.clipboard.writeText(values.join("\n"));
      toast(translate("Diagnostic summary copied"), { tone: "success" });
    } catch (error) {
      toast(translate("Could not copy the diagnostic summary"), { tone: "warning", detail: errorText(error) });
    }
  }

  const label = (run: CrimsonRun) => `${time(run.at)} · ${translate(outcomes[run.outcome])}`;

  return (
    <div class="crimson-tool page-enter">
      <header class="crimson-tool-heading">
        <h1>{translate("Logs")}</h1>
        <Show when={props.game}>
          <Button size="sm" loading={history.loading} icon={<RefreshCw />} onClick={() => void refetch()}>{translate("Refresh")}</Button>
        </Show>
      </header>
      <Show when={props.game}>
        {(game) => (
          <section class="panel crimson-startup-log">
            <header class="panel-header-inline">
              <h2 class="panel-title">{translate("Startup log")}</h2>
              <Show when={starting()}>
                <Button size="sm" onClick={() => setDialog({ type: "crimsonStartup", id: game().id })}>
                  {translate("View launch progress")}
                </Button>
              </Show>
            </header>
            <Show when={launchProgress()?.lines.length} fallback={
              <p class="panel-note">{translate("Launch output appears here as Crimson starts.")}</p>
            }>
              <pre
                ref={startupLog}
                class="crimson-live-log"
                aria-label={translate("Startup log")}
                tabIndex={0}
                onScroll={(event) => {
                  const log = event.currentTarget;
                  followLog = log.scrollHeight - log.clientHeight - log.scrollTop <= 24;
                }}
              >{launchProgress()?.lines.join("\n")}</pre>
            </Show>
            <Show when={launchProgress()?.error}>
              {(error) => <p class="crimson-alert" role="alert"><TriangleAlert />{error()}</p>}
            </Show>
          </section>
        )}
      </Show>
      <Show when={props.game?.id} keyed>
        {(id) => <CrimsonCachePanel gameId={id} />}
      </Show>
      <Show when={current()?.error}><p class="crimson-alert" role="alert"><TriangleAlert />{current()?.error}</p></Show>
      <Show when={focus()} fallback={
        <section class="panel crimson-tool-empty">
          <Show when={history.loading} fallback={
            <>
              <p>{translate(props.game ? "Run history appears here after Crimson starts." : "Choose the Crimson game folder first.")}</p>
              <Show when={!props.game}><Button size="sm" onClick={() => openCrimsonPage("play")}>{translate("Go to launch page")}</Button></Show>
            </>
          }><Spinner size={16} />{translate("Reading run history…")}</Show>
        </section>
      }>
        {(run) => (
          <section class="panel crimson-run-summary">
            <header class="panel-header-inline">
              <h2 class="panel-title">{translate("Run details")}</h2>
              <select class="select-control" aria-label={translate("Select a run")} value={run().id} onChange={(event) => setSelected(event.currentTarget.value)}>
                <For each={runs()}>{(entry) => <option value={entry.id}>{label(entry)}</option>}</For>
              </select>
            </header>
            <div class="crimson-run-state">
              <strong>{translate(outcomes[run().outcome])}</strong>
              <span>{translate(stages[run().stage])}</span>
              <Show when={code(run()) && run().exitCode !== 0}><code>{code(run())}</code></Show>
            </div>
            <Show when={run().error}>
              <div class="crimson-run-error">
                <p>{translate("Last logged error")}</p>
                <code>{translateBackend(run().error!)}</code>
              </div>
            </Show>
            <div class="panel-actions">
              <Button size="sm" icon={<FolderOpen />} disabled={!run().hasLog} onClick={() => void openLog(run())}>{translate("Open log")}</Button>
              <Button size="sm" icon={<ScrollText />} onClick={() => void copy(run())}>{translate("Copy diagnostic summary")}</Button>
            </div>
          </section>
        )}
      </Show>
      <Show when={props.game}>
        <section class="panel crimson-run-compare">
          <header class="panel-header-inline"><h2 class="panel-title">{translate("Compare runs")}</h2></header>
          <Show when={newer()} fallback={<p class="panel-note">{translate("Performance appears after Crimson records 3D frame samples.")}</p>}>
            {(currentRun) => (
              <>
                <Show when={!older()}>
                  <p class="panel-note">{translate("A second sampled run will enable side-by-side comparison.")}</p>
                </Show>
                <div class="crimson-metrics-wrap">
                  <table class="crimson-metrics">
                    <thead>
                      <tr>
                        <th scope="col">{translate("Measurement")}</th>
                        <th scope="col">
                          <select class="select-control" aria-label={translate("First run")} value={currentRun().id} onChange={(event) => setFirst(event.currentTarget.value)}>
                            <For each={comparable()}>{(entry) => <option value={entry.id}>{label(entry)}</option>}</For>
                          </select>
                        </th>
                        <Show when={older()}>
                          {(previous) => (
                            <th scope="col">
                              <select class="select-control" aria-label={translate("Second run")} value={previous().id} onChange={(event) => setSecond(event.currentTarget.value)}>
                                <For each={comparable().filter((entry) => entry.id !== currentRun().id)}>
                                  {(entry) => <option value={entry.id}>{label(entry)}</option>}
                                </For>
                              </select>
                            </th>
                          )}
                        </Show>
                      </tr>
                    </thead>
                    <tbody>
                      <For each={measures}>
                        {(metric) => (
                          <tr>
                            <th scope="row">{translate(metric.label)}</th>
                            <td>{metric.value(currentRun())}</td>
                            <Show when={older()}>{(previous) => <td>{metric.value(previous())}</td>}</Show>
                          </tr>
                        )}
                      </For>
                    </tbody>
                  </table>
                </div>
                <p class="panel-note crimson-metric-note">{translate("Display FPS is estimated from the recorded frame-generation multiplier. Compare the same scene for a fair reading.")}</p>
              </>
            )}
          </Show>
        </section>
      </Show>
    </div>
  );
}
