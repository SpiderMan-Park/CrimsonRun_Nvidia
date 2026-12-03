import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { CircleCheck, CircleX, FolderInput, Info, TriangleAlert } from "./components/icons";
import { createEffect, createSignal, ErrorBoundary, For, type JSX, Match, onCleanup, onMount, Show, Switch } from "solid-js";
import { AddGameDialog } from "./components/AddGameDialog";
import { ChangelogDialog } from "./components/ChangelogDialog";
import { FilesPanel, GameView } from "./components/GameView";
import { CrimsonLaunchView } from "./components/CrimsonLaunchView";
import { CrimsonStartupDialog } from "./components/CrimsonStartupDialog";
import { CrimsonRail, railFolded } from "./components/CrimsonRail";
import { CrimsonDiagnosticsView } from "./components/CrimsonDiagnosticsView";
import { CrimsonKeyboardView } from "./components/CrimsonKeyboardView";
import { LibraryView } from "./components/LibraryView";
import { PropertiesDialog } from "./components/PropertiesDialog";
import { SettingsDialog } from "./components/SettingsDialog";
import { Sidebar } from "./components/Sidebar";
import { Backdrop } from "./components/Backdrop";
import { Splash, SPLASH_DURATION_MS } from "./components/Splash";
import { RemoveDialog, RuntimesDialog, SavesDialog, ThreatsDialog, UpdateDialog } from "./components/SmallDialogs";
import { TitleBar } from "./components/TitleBar";
import { WelcomeDialog } from "./components/WelcomeDialog";
import { OverlayScrollbar } from "./components/ui/OverlayScrollbar";
import { gameMenuItems } from "./components/gameMenu";
import { ContextMenu } from "./components/ui/Menu";
import { Dialog } from "./components/ui/Dialog";
import { errorText } from "./lib/api";
import { setLanguage, translate } from "./lib/i18n";
import { applyAccent } from "./lib/theme";
import { contextMenu, dialog, importCrimson, init, launch, openCrimsonPage, crimsonGame, crimsonPage, CRIMSON_HOME, selectedGame, selectedId, setContextMenu, setDialog, startHidden, store } from "./lib/store";
import { dismiss, toast, toasts } from "./lib/toast";

export function App() {
  let search: HTMLInputElement | undefined;
  const crimsonHub = () => selectedId() === CRIMSON_HOME;
  let content: HTMLElement | undefined;
  const [dropping, setDropping] = createSignal(false);
  const [failed, setFailed] = createSignal("");
  const [splashPlay, setSplashPlay] = createSignal(false);
  const [showSplash, setShowSplash] = createSignal(true);

  onMount(async () => {
    try {
      await init();
    } catch (e) {
      setFailed(errorText(e));
    }
    // The window starts hidden so it never flashes white; show it once the first frame is ready.
    // The launch animation can be turned off in Settings > Appearance.
    if (!store.settings.launchAnimation) setShowSplash(false);
    // The first time CrimsonRun opens: a welcome, once the launch animation has finished.
    if (!store.settings.welcomeSeen && selectedId() !== CRIMSON_HOME) {
      setTimeout(() => {
        if (!dialog() && !store.settings.welcomeSeen && selectedId() !== CRIMSON_HOME) {
          setDialog({ type: "welcome" });
        }
      }, store.settings.launchAnimation && !store.settings.reduceMotion ? SPLASH_DURATION_MS + 30 : 300);
    }
    // Started with the system: wait in the tray instead of opening.
    if (startHidden()) setSplashPlay(true);
    else
      requestAnimationFrame(() => {
        void getCurrentWindow()
          .show()
          .finally(() => setSplashPlay(true));
      });

    const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
      const kind = event.payload.type;
      if (kind === "enter" || kind === "over") setDropping(true);
      else setDropping(false);
      if (kind === "drop") {
        const path = event.payload.paths[0];
        if (path && !dialog()) {
          if (crimsonHub()) {
            void importCrimson(path).catch((failure) => toast(translate("Could not use that folder"), {
              tone: "danger", detail: errorText(failure),
            }));
          } else setDialog({ type: "add", path });
        }
        else if (path) toast(translate("Close the open dialog first, then drop the folder again."));
      }
    });
    onCleanup(unlisten);
  });

  const onKey = (e: KeyboardEvent) => {
    const mod = e.ctrlKey || e.metaKey;
    if (dialog() || document.body.hasAttribute("data-dialog-open")) return;
    if (mod && e.key.toLowerCase() === "f") {
      e.preventDefault();
      const input = crimsonHub() ? content?.querySelector<HTMLInputElement>("[data-crimson-key-search]") : search;
      input?.focus();
      input?.select();
    } else if (mod && e.key.toLowerCase() === "n") {
      e.preventDefault();
      if (crimsonHub()) {
        openCrimsonPage("play");
        queueMicrotask(() => content?.querySelector<HTMLButtonElement>("[data-crimson-folder]:enabled")?.click());
      } else setDialog({ type: "add" });
    } else if (mod && e.key === ",") {
      e.preventDefault();
      setDialog({ type: "settings" });
    } else if (mod && e.key === "Enter") {
      e.preventDefault();
      if (selectedId() === CRIMSON_HOME) {
        if (crimsonPage() === "play") content?.querySelector<HTMLButtonElement>("[data-crimson-play]")?.click();
      } else {
        const game = selectedGame();
        if (game) void launch(game.id);
      }
    }
  };
  document.addEventListener("keydown", onKey);
  onCleanup(() => document.removeEventListener("keydown", onKey));

  // Disable the webview's own context menu and reload shortcuts in release builds.
  if (!import.meta.env.DEV) {
    const block = (e: Event) => {
      const target = e.target as HTMLElement;
      if (!target.closest("input, textarea")) e.preventDefault();
    };
    document.addEventListener("contextmenu", block);
    onCleanup(() => document.removeEventListener("contextmenu", block));
  }

  createEffect(() => {
    document.documentElement.toggleAttribute("data-reduce-motion", store.settings.reduceMotion);
  });
  createEffect(() => applyAccent(store.settings.accent));
  createEffect(() => {
    if (crimsonHub()) {
      crimsonPage();
      if (content) content.scrollTop = 0;
    }
  });
  createEffect(() => {
    const language = store.settings.language;
    document.documentElement.lang = language;
    setLanguage(language);
  });

  return (
    <div class="app" data-os={store.hostOs || undefined} data-backdrop={store.settings.backdrop !== "none" || undefined}>
      <Backdrop />
      <TitleBar />
      <div class="shell" data-crimson={crimsonHub() || undefined} data-rail-folded={railFolded() || undefined}>
        <Show when={crimsonHub()} fallback={<Sidebar searchRef={(el) => (search = el)} />}>
          <CrimsonRail />
        </Show>
        <div class="content-frame">
        <main class="content" ref={content} data-ready={store.ready || undefined}>
          <Show when={!failed()} fallback={<StartupError message={failed()} />}>
            <Show when={store.ready}>
              <Guard>
                <Switch fallback={<LibraryView />}>
                  <Match when={crimsonHub()}>
                    <CrimsonLaunchView game={crimsonGame()} hidden={crimsonPage() !== "play"} />
                    <Switch>
                      <Match when={crimsonPage() === "diagnostics"}><CrimsonDiagnosticsView game={crimsonGame()} /></Match>
                      <Match when={crimsonPage() === "keyboard"}><CrimsonKeyboardView game={crimsonGame()} /></Match>
                    </Switch>
                  </Match>
                  <Match when={selectedGame()} keyed>
                    {(game) => <GameView game={game} />}
                  </Match>
                </Switch>
              </Guard>
            </Show>
          </Show>
        </main>
        <OverlayScrollbar target={() => content} />
        </div>
      </div>

      <Show when={dropping()}>
        <div class="drop-overlay" aria-hidden="true">
          <div class="drop-card">
            <FolderInput />
            <span>{translate(crimsonHub() ? "Drop to use this game folder" : "Drop to add this game")}</span>
          </div>
        </div>
      </Show>

      <Show when={dialog()} keyed>
        {(d) => (
          <Guard onReset={() => setDialog(null)}>
          <Switch>
            <Match when={d.type === "add" && d}>{(a) => <AddGameDialog initialPath={a().path} />}</Match>
            <Match when={d.type === "settings" && d}>{(s) => <SettingsDialog section={s().section} />}</Match>
            <Match when={d.type === "properties" && d}>
              {(p) => (
                <Show when={store.games.find((g) => g.id === p().id)} keyed>
                  {(game) => <PropertiesDialog game={game} tab={p().tab} />}
                </Show>
              )}
            </Match>
            <Match when={d.type === "remove" && d}>
              {(r) => (
                <Show when={store.games.find((g) => g.id === r().id)} keyed>
                  {(game) => <RemoveDialog game={game} />}
                </Show>
              )}
            </Match>
            <Match when={d.type === "saves" && d}>
              {(r) => (
                <Show when={store.games.find((g) => g.id === r().id)} keyed>
                  {(game) => <SavesDialog game={game} manage={r().manage} />}
                </Show>
              )}
            </Match>
            <Match when={d.type === "crimsonStartup" && d}>
              {(startup) => <CrimsonStartupDialog gameId={startup().id} />}
            </Match>
            <Match when={d.type === "crimsonFiles" && d}>
              {(r) => (
                <Show when={store.games.find((g) => g.id === r().id)} keyed>
                  {(game) => (
                    <Dialog title={translate("Check game files")} class="crimson-files-dialog" size="lg" onClose={() => setDialog(null)}>
                      <FilesPanel game={game} embedded />
                    </Dialog>
                  )}
                </Show>
              )}
            </Match>
            <Match when={d.type === "threats" && d}>
              {(r) => (
                <Show when={store.games.find((g) => g.id === r().id)} keyed>
                  {(game) => <ThreatsDialog game={game} crimsonMode={r().crimsonMode} />}
                </Show>
              )}
            </Match>
            <Match when={d.type === "runtimes" && d}>
              {(r) => (
                <Show when={store.games.find((g) => g.id === r().id)} keyed>
                  {(game) => <RuntimesDialog game={game} runtimes={r().runtimes} crimsonMode={r().crimsonMode} />}
                </Show>
              )}
            </Match>
            <Match when={d.type === "update"}>
              <UpdateDialog />
            </Match>
            <Match when={d.type === "changelog"}>
              <ChangelogDialog />
            </Match>
            <Match when={d.type === "welcome"}>
              <WelcomeDialog />
            </Match>
          </Switch>
          </Guard>
        )}
      </Show>

      <Show when={contextMenu()} keyed>
        {(menu) => (
          <Show when={store.games.find((g) => g.id === menu.gameId)}>
            {(game) => (
              <ContextMenu x={menu.x} y={menu.y} items={gameMenuItems(game())} onClose={() => setContextMenu(null)} />
            )}
          </Show>
        )}
      </Show>

      <Show when={showSplash()}>
        <Splash play={splashPlay()} reduceMotion={store.settings.reduceMotion} />
      </Show>

      <div class="toasts" role="status" aria-live="polite">
        <For each={toasts()}>
          {(t) => (
            <div class="toast" data-tone={t.tone} data-leaving={t.leaving || undefined} onClick={() => dismiss(t.id)}>
              <Switch fallback={<Info class="toast-icon" />}>
                <Match when={t.tone === "success"}>
                  <CircleCheck class="toast-icon" />
                </Match>
                <Match when={t.tone === "warning"}>
                  <TriangleAlert class="toast-icon" />
                </Match>
                <Match when={t.tone === "danger"}>
                  <CircleX class="toast-icon" />
                </Match>
              </Switch>
              <div class="toast-copy">
                <span class="toast-title">{t.title}</span>
                <Show when={t.detail}>
                  <span class="toast-detail">{t.detail}</span>
                </Show>
              </div>
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

/** Keeps one broken view from blanking the whole window. */
function Guard(props: { children: JSX.Element; onReset?: () => void }) {
  return (
    <ErrorBoundary
      fallback={(error, reset) => {
        console.error(error);
        return (
          <div class="empty">
            <h1 class="empty-title">{translate("This view ran into a problem")}</h1>
            <p class="empty-text">{errorText(error)}</p>
            <button
              type="button"
              class="btn btn-secondary btn-md"
              onClick={() => {
                props.onReset?.();
                reset();
              }}
            >
              {translate("Try again")}
            </button>
          </div>
        );
      }}
    >
      {props.children}
    </ErrorBoundary>
  );
}

function StartupError(props: { message: string }) {
  return (
    <div class="empty">
      <h1 class="empty-title">{translate("CrimsonRun could not open your library")}</h1>
      <p class="empty-text">{props.message}</p>
    </div>
  );
}
