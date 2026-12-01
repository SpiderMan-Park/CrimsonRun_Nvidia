import { createSignal, For, Show } from "solid-js";
import { api, errorText } from "../lib/api";
import { language, translate, translateBackend, type Message } from "../lib/i18n";
import { openCrimsonPage, setDialog, store } from "../lib/store";
import type { CrimsonStartupProgress } from "../lib/types";
import { Check, ScrollText, Square, TriangleAlert } from "./icons";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Progress, Spinner } from "./ui/Spinner";

const steps = [
  { stage: "checking", label: "Checking launch requirements" },
  { stage: "starting", label: "Starting Crimson" },
  { stage: "preparing", label: "Preparing shaders" },
  { stage: "loading", label: "Loading the game" },
] as const;

const checking: CrimsonStartupProgress = {
  stage: "checking",
  setup: null,
  notice: null,
  plannedMode: null,
  plannedOptions: null,
  cachedShaders: null,
  reusedShaders: false,
  preparingPipelines: false,
  shaderFallback: false,
  lines: [],
};

export function CrimsonStartupDialog(props: { gameId: string }) {
  const [stopping, setStopping] = createSignal(false);
  const [stopError, setStopError] = createSignal("");
  const progress = (): CrimsonStartupProgress & { error?: string } => store.crimsonStartup[props.gameId] ?? checking;
  const step = () => steps.findIndex((item) => item.stage === progress().stage);
  const activeLabel = (): Message => {
    if (stopping()) return "Stopping Crimson…";
    if (progress().setup?.kind === "nvidia") return "Installing NVIDIA components";
    if (progress().setup?.kind === "keyPrompts") return "Preparing PC key prompts";
    if (progress().setup?.kind === "shaderCache") return "Importing the graphics cache";
    if (progress().stage === "preparing" && progress().preparingPipelines) return "Preparing recorded graphics pipelines";
    return steps[step()]?.label ?? "Loading the game";
  };
  const cacheMessage = () => {
    if (progress().shaderFallback) return translate("Shader preparation did not finish. Compiling during play.");
    const count = progress().cachedShaders?.toLocaleString(language());
    if (progress().reusedShaders) {
      return count ? translate("Reused the prepared shader cache ({count} shaders).", { count })
        : translate("Reused the prepared shader cache.");
    }
    return count ? translate("{count} shaders in the cache", { count }) : "";
  };
  const close = () => setDialog(null);
  const viewLogs = () => {
    close();
    openCrimsonPage("diagnostics");
  };
  const canStop = () => !!store.running[props.gameId] && !stopping();

  async function stopLaunch() {
    if (!canStop()) return;
    setStopping(true);
    setStopError("");
    try {
      await api.stop(props.gameId);
    } catch (error) {
      setStopError(errorText(error));
      setStopping(false);
    }
  }

  return (
    <Dialog
      title={translate(progress().error ? "Launch failed" : "Launching the game")}
      description={store.games.find((game) => game.id === props.gameId)?.name}
      class="crimson-startup-dialog"
      size="lg"
      busy={!progress().error}
      onClose={close}
      footer={
        <Show when={progress().error} fallback={
          <>
            <Button variant="secondary" icon={<Square />} loading={stopping()} disabled={!canStop()} onClick={() => void stopLaunch()}>
              {translate("Stop launch")}
            </Button>
            <div class="dialog-footer-spacer" />
            <Button variant="ghost" icon={<ScrollText />} onClick={viewLogs}>{translate("View launch logs")}</Button>
          </>
        }>
          <Button variant="secondary" icon={<ScrollText />} onClick={viewLogs}>{translate("View launch logs")}</Button>
          <Button variant="ghost" onClick={close}>{translate("Close")}</Button>
        </Show>
      }
    >
      <section class="crimson-startup" data-stage={progress().stage}>
        <Show when={progress().error} fallback={
          <>
            <Progress value={null} label={translate(activeLabel())} />
            <ol class="crimson-startup-steps">
              <For each={steps}>
                {(item, index) => (
                  <li data-step={index() === step() ? "active" : index() < step() ? "done" : undefined}
                      aria-current={index() === step() ? "step" : undefined}>
                    <span class="crimson-startup-dot" aria-hidden="true">
                      <Show when={index() < step()}><Check /></Show>
                      <Show when={index() === step()}><Spinner size={14} /></Show>
                    </span>
                    <span>{translate(index() === step() ? activeLabel() : item.label)}</span>
                  </li>
                )}
              </For>
            </ol>
          </>
        }>
          {(failure) => <p class="crimson-startup-error" role="alert"><TriangleAlert /><span>{failure()}</span></p>}
        </Show>
        <Show when={stopError()}>
          {(error) => <p class="crimson-startup-error" role="alert"><TriangleAlert /><span>{error()}</span></p>}
        </Show>
        <Show when={progress().notice}>
          {(notice) => <p class="crimson-startup-note" role="status">{translateBackend(notice())}</p>}
        </Show>
        <Show when={cacheMessage()}>
          {(message) => <p class="crimson-startup-note" role="status">{message()}</p>}
        </Show>
      </section>
    </Dialog>
  );
}
