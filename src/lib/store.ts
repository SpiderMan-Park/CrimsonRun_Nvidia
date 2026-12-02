import { batch, createMemo, createSignal } from "solid-js";
import { createStore, produce, reconcile } from "solid-js/store";
import { api, errorText, events } from "./api";
import { count, duration, playtime } from "./format";
import { toast } from "./toast";
import { selectedCrimsonMode } from "./crimsonLaunch";
import type { Game, Runtime, ScanReport, CrimsonLaunchOptions, CrimsonMode, CrimsonStartupProgress, Settings, TaskProgress, VerifyMode, VerifyReport } from "./types";
import { checkForUpdates, loadVersion } from "./updater";
import { DEFAULT_LANGUAGE, language, translate, translateBackend } from "./i18n";

const defaultSettings: Settings = {
  language: DEFAULT_LANGUAGE,
  launchBehavior: "minimize",
  restoreOnExit: true,
  verifyBeforeLaunch: false,
  checkForUpdates: true,
  librarySort: "recent",
  autoArtwork: true,
  steamgriddbKey: "",
  reduceMotion: false,
  scanNewGames: true,
  winePath: "",
  saveDatabase: true,
  cloudBackupDir: "",
  discordPresence: true,
  discordAppId: "",
  closeToTray: false,
  startWithSystem: false,
  globalShortcut: "Alt+Shift+S",
  igdbClientId: "",
  igdbClientSecret: "",
  backdrop: "none",
  backdropImage: "",
  backdropStrength: 60,
  accent: "blue",
  launchAnimation: true,
  welcomeSeen: false,
};

interface AppStore {
  ready: boolean;
  games: Game[];
  settings: Settings;
  /** Game id -> session start (Unix seconds). */
  running: Record<string, number>;
  launching: Record<string, boolean>;
  crimsonStartup: Record<string, (CrimsonStartupProgress & { error?: string }) | undefined>;
  tasks: Record<string, TaskProgress | undefined>;
  /** The latest full report per game, for this run of the app. */
  reports: Record<string, VerifyReport | undefined>;
  dataDir: string;
  embeddedEngine: boolean;
  embeddedNvidia: boolean;
  embeddedWebview: boolean;
  hostArch: string;
  hostOs: string;
  repository: string | null;
  updatesConfigured: boolean;
  discordBuiltin: boolean;
  crimsonGameId: string | null;
}

export const [store, setStore] = createStore<AppStore>({
  ready: false,
  games: [],
  settings: defaultSettings,
  running: {},
  launching: {},
  crimsonStartup: {},
  tasks: {},
  reports: {},
  dataDir: "",
  embeddedEngine: false,
  embeddedNvidia: false,
  embeddedWebview: false,
  hostArch: "",
  hostOs: "",
  discordBuiltin: false,
  crimsonGameId: null,
  repository: null,
  updatesConfigured: false,
});

let savedSettings = { ...defaultSettings };
let settingsWrites = Promise.resolve();
let pendingSettingsWrites = 0;

// ---------------------------------------------------------------------------------------------
// Navigation and dialogs

const SELECTED_KEY = "crimsonrun.selected";
const CRIMSON_GAME_KEY = "crimsonrun.crimson-game";
export const CRIMSON_HOME = "@crimson";
export type CrimsonPage = "play" | "diagnostics" | "keyboard";
export const [crimsonPage, setCrimsonPage] = createSignal<CrimsonPage>("play");

export function openCrimsonPage(page: CrimsonPage) {
  setCrimsonPage(page);
  select(CRIMSON_HOME);
}

function readSelection(key: string): string | null {
  try {
    const value = localStorage.getItem(key);
    if (key === SELECTED_KEY && value === "@scarlett") return CRIMSON_HOME;
    if (key === CRIMSON_GAME_KEY && value === null) {
      return localStorage.getItem("crimsonrun.scarlett-game");
    }
    return value;
  } catch {
    return null;
  }
}

const [selectedId, setSelectedIdRaw] = createSignal<string | null>(readSelection(SELECTED_KEY));
export { selectedId };

export function select(id: string | null) {
  setSelectedIdRaw(id);
  try {
    if (id) localStorage.setItem(SELECTED_KEY, id);
    else localStorage.removeItem(SELECTED_KEY);
  } catch {
    // Storage is a convenience only.
  }
}

export const [query, setQuery] = createSignal("");

export type Dialog =
  | { type: "add"; path?: string }
  | { type: "settings"; section?: SettingsSection }
  | { type: "properties"; id: string; tab?: PropertiesTab }
  | { type: "remove"; id: string }
  | { type: "saves"; id: string; manage?: boolean }
  | { type: "crimsonFiles"; id: string }
  | { type: "crimsonStartup"; id: string }
  | { type: "threats"; id: string; crimsonMode?: CrimsonMode }
  | { type: "runtimes"; id: string; runtimes: Runtime[]; crimsonMode?: CrimsonMode }
  | { type: "update" }
  | { type: "changelog" }
  | { type: "welcome" };

export type PropertiesTab = "general" | "launch" | "saves" | "artwork";

/** Bumped whenever a game's save backups may have changed, so open views reload them. */
export const [savesVersion, setSavesVersion] = createSignal(0);

/** The latest full scan report per game, for this run of the app. */
const [scanReports, setScanReports] = createStore<Record<string, ScanReport | undefined>>({});
export { scanReports };

export type SettingsSection = "general" | "appearance" | "games" | "integrations" | "updates" | "about";

export const [dialog, setDialog] = createSignal<Dialog | null>(null);

/** The game whose right-click menu is open, and where. */
export const [contextMenu, setContextMenu] = createSignal<{ gameId: string; x: number; y: number } | null>(null);

export function openContextMenu(gameId: string, e: MouseEvent) {
  e.preventDefault();
  setContextMenu({ gameId, x: e.clientX, y: e.clientY });
}

export const selectedGame = createMemo(() => store.games.find((g) => g.id === selectedId()) ?? null);
export const crimsonGame = createMemo(() => store.games.find((g) => g.id === store.crimsonGameId) ?? null);

const HIDDEN_KEY = "crimsonrun.showHidden";

function readShowHidden(): boolean {
  try {
    return localStorage.getItem(HIDDEN_KEY) === "1";
  } catch {
    return false;
  }
}

/** Hidden games appear in the library only while this is on (sidebar sort menu). */
const [showHidden, setShowHiddenRaw] = createSignal(readShowHidden());
export { showHidden };

export function setShowHidden(show: boolean) {
  setShowHiddenRaw(show);
  try {
    localStorage.setItem(HIDDEN_KEY, show ? "1" : "0");
  } catch {
    // A convenience only.
  }
}

export const visibleGames = createMemo(() => {
  const q = query().trim().toLowerCase();
  const list = store.games.filter((g) => (showHidden() || !g.hidden) && (!q || g.name.toLowerCase().includes(q)));
  const sort = store.settings.librarySort;
  const locale = language();
  return [...list].sort((a, b) => {
    if (a.favorite !== b.favorite) return a.favorite ? -1 : 1;
    if (sort === "name") return a.name.localeCompare(b.name, locale, { sensitivity: "base" });
    if (sort === "playtime") return b.playtimeSecs - a.playtimeSecs || a.name.localeCompare(b.name, locale);
    return (b.lastPlayed ?? b.addedAt) - (a.lastPlayed ?? a.addedAt);
  });
});

// ---------------------------------------------------------------------------------------------
// Startup

const [startHidden, setStartHidden] = createSignal(false);
export { startHidden };

export async function init() {
  const [boot] = await Promise.all([api.bootstrap(), loadVersion()]);
  savedSettings = { ...boot.settings };
  const preferredCrimson = readSelection(CRIMSON_GAME_KEY);
  const activeCrimson = boot.games.some((game) => game.id === preferredCrimson) ? preferredCrimson : boot.crimsonGameId;
  setStartHidden(boot.startHidden);
  batch(() => {
    setStore({
      ready: true,
      games: boot.games,
      settings: boot.settings,
      running: Object.fromEntries(boot.running.map((r) => [r.gameId, r.startedAt])),
      dataDir: boot.dataDir,
      embeddedEngine: boot.embeddedEngine,
      embeddedNvidia: boot.embeddedNvidia,
      embeddedWebview: boot.embeddedWebview,
      hostArch: boot.hostArch,
      hostOs: boot.hostOs,
      discordBuiltin: boot.discordBuiltin,
      repository: boot.repository,
      updatesConfigured: boot.updatesConfigured,
      crimsonGameId: activeCrimson,
    });
    if (activeCrimson || (boot.hostOs === "windows" && !boot.games.length)) {
      select(CRIMSON_HOME);
    } else if (selectedId() !== CRIMSON_HOME && selectedId() && !boot.games.some((g) => g.id === selectedId())) {
      select(boot.crimsonGameId ? CRIMSON_HOME : null);
    }
  });

  await Promise.all([
    events.gameUpdated(upsert),
    events.taskProgress((p) => setStore("tasks", p.gameId, p.done ? undefined : p)),
    events.scanFinished(onScanFinished),
    events.playRequest(playFromShortcut),
    events.session((e) => {
      if (e.state === "startup") {
        batch(() => {
          setStore("crimsonStartup", e.gameId, e.progress);
          if (e.progress.stage === "rendering") closeCrimsonStartup(e.gameId);
        });
        return;
      }
      if (e.state === "running") {
        setStore("running", e.gameId, e.startedAt);
        setStore("launching", e.gameId, false);
        return;
      }
      setStore(
        "running",
        produce((r) => {
          delete r[e.gameId];
        }),
      );
      if (e.startupError) {
        recordStartupError(e.gameId, translateBackend(e.startupError));
      } else {
        closeCrimsonStartup(e.gameId);
      }
      if (e.game) upsert(e.game);
      setSavesVersion((v) => v + 1);
      const name = e.game?.name ?? translate("The game");
      if (e.backupError) toast(translate("Could not back up saves"), {
        tone: "warning", detail: translateBackend(e.backupError),
      });
      if (e.startupError || e.stopped) return;
      if (e.exitHint) {
        toast(translate("{game} stopped with an error", { game: name }), {
          tone: "warning",
          detail: translateBackend(e.exitHint),
          duration: 9000,
        });
      } else if (e.seconds < 10 && e.exitCode !== null && e.exitCode !== 0) {
        toast(translate("{game} closed right away", { game: name }), {
          tone: "warning",
          detail: translate("It exited with code {code}. Verify its files or check its launch options.", { code: e.exitCode }),
        });
      } else if (e.seconds >= 60) {
        toast(translate("Session ended · {time}", { time: playtime(e.seconds) }), { detail: name });
      }
    }),
  ]);

  // CrimsonRun was opened from a game shortcut or a crimsonrun:// link.
  const requested = await api.takeLaunchRequest().catch(() => null);
  if (requested) playFromShortcut(requested);

  if (store.updatesConfigured && store.settings.checkForUpdates && !import.meta.env.DEV) {
    setTimeout(() => void checkForUpdates(false), 3000);
  }
}

function upsert(game: Game) {
  const index = store.games.findIndex((g) => g.id === game.id);
  if (index === -1) setStore("games", (list) => [...list, game]);
  else setStore("games", index, reconcile(game));
}

// ---------------------------------------------------------------------------------------------
// Actions. Each reports its own failure, so callers can fire and forget.

/** Runs `work`, keeping its loader visible for at least `ms` so fast tasks do not flash. */
async function atLeast<T>(work: Promise<T>, ms = 600): Promise<T> {
  const [result] = await Promise.all([work, new Promise((r) => setTimeout(r, ms))]);
  return result;
}

let lastPlayRequest = { id: "", at: 0 };

/** A shortcut or crimsonrun:// link asked for a game: show it and start it. */
function playFromShortcut(id: string) {
  const now = Date.now();
  // A link can arrive twice (as an argument and as a link event); start the game once.
  if (lastPlayRequest.id === id && now - lastPlayRequest.at < 3000) return;
  lastPlayRequest = { id, at: now };
  if (!store.games.some((g) => g.id === id)) {
    toast(translate("That game is no longer in your library"), { tone: "warning" });
    return;
  }
  if (id === store.crimsonGameId) openCrimsonPage("play");
  else select(id);
  void launch(id);
}

/**
 * Starts a game. Asks first when its last virus scan found threats, and when a system runtime
 * it needs (Visual C++, DirectX, .NET) is missing. `skip` lists the questions already answered.
 */
export async function launch(
  id: string,
  options: { threats?: boolean; runtimes?: boolean; crimsonMode?: CrimsonMode } = {},
) {
  if (store.launching[id] || store.running[id]) return;
  const game = store.games.find((g) => g.id === id);
  const crimsonMode = options.crimsonMode
    ?? (id === store.crimsonGameId && game ? selectedCrimsonMode(game) : undefined);
  if (!options.threats && game?.lastScan?.status === "threats") {
    setDialog({ type: "threats", id, crimsonMode });
    return;
  }
  const managed = id === store.crimsonGameId || !!crimsonMode;
  batch(() => {
    setStore("launching", id, true);
    if (managed) {
      setStore("crimsonStartup", id, undefined);
      setDialog({ type: "crimsonStartup", id });
    }
  });
  try {
    if (!managed && !options.runtimes && store.hostOs === "windows") {
      const missing = await missingRuntimes(id);
      if (missing.length > 0) {
        setDialog({ type: "runtimes", id, runtimes: missing, crimsonMode });
        return;
      }
    }
    await api.launch(id, crimsonMode);
  } catch (e) {
    if (managed) recordStartupError(id, errorText(e));
    else toast(translate("Could not start the game"), { tone: "danger", detail: errorText(e) });
  } finally {
    setStore("launching", id, false);
  }
}

function closeCrimsonStartup(id: string) {
  setDialog((current) => current?.type === "crimsonStartup" && current.id === id ? null : current);
}

function recordStartupError(id: string, error: string) {
  const previous = store.crimsonStartup[id];
  setStore("crimsonStartup", id, {
    stage: previous?.stage ?? "checking",
    setup: null,
    notice: previous?.notice ?? null,
    plannedMode: previous?.plannedMode ?? null,
    plannedOptions: previous?.plannedOptions ?? null,
    cachedShaders: previous?.cachedShaders ?? null,
    reusedShaders: previous?.reusedShaders ?? false,
    preparingPipelines: previous?.preparingPipelines ?? false,
    shaderFallback: previous?.shaderFallback ?? false,
    lines: previous?.lines ?? [],
    error,
  });
}

/** Runtimes a game needs that this computer lacks. A failed check never blocks playing. */
export async function missingRuntimes(id: string): Promise<Runtime[]> {
  try {
    return (await api.checkRuntimes(id)).filter((r) => !r.installed);
  } catch {
    return [];
  }
}

export async function createShortcut(id: string, place: "desktop" | "startMenu") {
  try {
    await api.createShortcut(id, place);
    toast(place === "desktop" ? translate("Desktop shortcut created") : translate("Added to the Start menu"), {
      tone: "success",
      detail: translate("It starts the game through CrimsonRun, so play time and save backups still work."),
    });
  } catch (e) {
    toast(translate("Could not create the shortcut"), { tone: "danger", detail: errorText(e) });
  }
}

export async function fetchDetails(id: string) {
  try {
    upsert(await api.fetchDetails(id));
    toast(translate("Game details updated"), { tone: "success" });
  } catch (e) {
    toast(translate("No details found"), { tone: "warning", detail: errorText(e) });
  }
}

export async function setOffline(id: string, offline: boolean) {
  try {
    upsert(await api.setOffline(id, offline));
    toast(offline ? translate("Blocked from going online") : translate("Online access allowed again"), {
      tone: "success",
      detail: offline ? translate("Windows Firewall now stops the game's programs from reaching the internet.") : undefined,
    });
  } catch (e) {
    toast(translate("Could not change online access"), { tone: "danger", detail: errorText(e) });
  }
}

export async function copyLaunchLink(id: string) {
  try {
    const link = await api.launchLink(id);
    await navigator.clipboard.writeText(link);
    toast(translate("Launch link copied"), { tone: "success", detail: link });
  } catch (e) {
    toast(translate("Could not copy the link"), { tone: "danger", detail: errorText(e) });
  }
}

export async function stop(id: string) {
  try {
    await api.stop(id);
  } catch (e) {
    toast(translate("Could not stop the game"), { tone: "danger", detail: errorText(e) });
  }
}

export async function verify(id: string, mode: VerifyMode) {
  setStore("tasks", id, { gameId: id, task: "verify", progress: { doneFiles: 0, totalFiles: 0, doneBytes: 0, totalBytes: 0 } });
  try {
    const report = await atLeast(api.verify(id, mode));
    setStore("reports", id, report);
    if (report.cancelled) toast(translate("Verification cancelled"));
    else if (report.status === "fail") toast(translate("Problems found"), { tone: "danger", detail: firstProblem(report) });
    else if (report.status === "warn") toast(translate("Verified with warnings"), { tone: "warning", detail: firstProblem(report) });
    else {
      const what = report.filesChecked > 0 ? count(report.filesChecked, "file") : translate("Executable");
      toast(translate("Everything checks out"), {
        tone: "success",
        detail: translate("{what} verified in {duration}.", { what, duration: duration(report.durationMs) }),
      });
    }
    return report;
  } catch (e) {
    toast(translate("Verification failed"), { tone: "danger", detail: errorText(e) });
    return null;
  } finally {
    setStore("tasks", id, undefined);
  }
}

export async function recordBaseline(id: string) {
  setStore("tasks", id, { gameId: id, task: "baseline", progress: { doneFiles: 0, totalFiles: 0, doneBytes: 0, totalBytes: 0 } });
  try {
    const info = await atLeast(api.createBaseline(id));
    if (info) toast(translate("Baseline recorded"), {
      tone: "success",
      detail: translate("{count} will be checked from now on.", { count: count(info.files, "file") }),
    });
    else toast(translate("Baseline cancelled"));
    return info;
  } catch (e) {
    toast(translate("Could not record a baseline"), { tone: "danger", detail: errorText(e) });
    return null;
  } finally {
    setStore("tasks", id, undefined);
  }
}

export async function scan(id: string) {
  setStore("tasks", id, { gameId: id, task: "scan", progress: { doneFiles: 0, totalFiles: 0, doneBytes: 0, totalBytes: 0 } });
  try {
    await atLeast(api.scanGame(id));
  } catch (e) {
    toast(translate("Virus scan failed"), { tone: "danger", detail: errorText(e) });
  } finally {
    setStore("tasks", id, undefined);
  }
}

function onScanFinished(report: ScanReport) {
  setScanReports(report.gameId, report);
  const name = store.games.find((g) => g.id === report.gameId)?.name ?? translate("This game");
  if (report.status === "threats") {
    toast(translate("Threats found in {game}", { game: name }), {
      tone: "danger",
      detail: translate("{count} flagged by {engine}. Open the game to see which.", {
        count: count(report.threats.length, "file"),
        engine: translateBackend(report.engine),
      }),
      duration: 10000,
    });
  } else if (report.status === "clean") {
    toast(translate("No threats found"), {
      tone: "success",
      detail: translate("{game}: {count} scanned.", { game: name, count: count(report.filesScanned, "program file") }),
    });
  } else if (report.status === "unavailable") {
    toast(translate("Virus scan unavailable"), { tone: "warning", detail: report.message ? translateBackend(report.message) : undefined });
  }
}

export async function backupSaves(id: string) {
  try {
    const backup = await api.backupSaves(id);
    setSavesVersion((v) => v + 1);
    if (backup) toast(translate("Saves backed up"), {
      tone: "success",
      detail: translate("{count} copied.", { count: count(backup.files, "file") }),
    });
    else toast(translate("Nothing to back up"), { detail: translate("The save folder is empty.") });
  } catch (e) {
    toast(translate("Could not back up saves"), { tone: "danger", detail: errorText(e) });
  }
}

export async function restoreSaves(id: string, backupId: string) {
  try {
    await api.restoreSaves(id, backupId);
    setSavesVersion((v) => v + 1);
    toast(translate("Saves restored"), { tone: "success", detail: translate("Your saves from before the restore were backed up too.") });
    return true;
  } catch (e) {
    toast(translate("Could not restore saves"), { tone: "danger", detail: errorText(e) });
    return false;
  }
}

export async function cancelTask(id: string) {
  await api.cancelTask(id).catch(() => undefined);
}

export async function saveCrimsonLaunchOptions(id: string, options: CrimsonLaunchOptions) {
  const updated = await api.saveCrimsonLaunchOptions(id, options);
  upsert(updated);
}

export async function patchGame(id: string, patch: Parameters<typeof api.updateGame>[1]) {
  try {
    const game = await api.updateGame(id, patch);
    upsert(game);
    return game;
  } catch (e) {
    toast(translate("Could not save"), { tone: "danger", detail: errorText(e) });
    return null;
  }
}

export async function findCrimsonSaves(id: string) {
  try {
    const game = await api.findCrimsonSaves(id);
    upsert(game);
    toast(translate("Crimson save folder found"), { tone: "success" });
  } catch (error) {
    toast(translate("Could not locate the save folder"), { tone: "warning", detail: errorText(error) });
  }
}

export async function importCrimson(path: string) {
  const active = store.crimsonGameId;
  if (active && (store.running[active] || store.launching[active])) {
    throw translate("Stop Crimson before changing the game folder.");
  }
  const game = await api.importCrimson(path);
  try { localStorage.setItem(CRIMSON_GAME_KEY, game.id); } catch { /* The preference can still apply this session. */ }
  batch(() => {
    upsert(game);
    setStore("crimsonGameId", game.id);
    openCrimsonPage("play");
  });
}

export async function addGame(...args: Parameters<typeof api.addGame>) {
  const game = await api.addGame(...args);
  upsert(game);
  select(game.id);
  return game;
}

export async function removeGame(id: string) {
  const game = store.games.find((g) => g.id === id);
  try {
    await api.removeGame(id);
    batch(() => {
      setStore("games", (list) => list.filter((g) => g.id !== id));
      if (selectedId() === id) select(null);
    });
    toast(translate("{game} removed from your library", { game: game?.name ?? translate("Game") }), {
      detail: translate("Its files on disk were not touched."),
    });
  } catch (e) {
    toast(translate("Could not remove the game"), { tone: "danger", detail: errorText(e) });
  }
}

export async function setArtwork(id: string, kind: Parameters<typeof api.setArtwork>[1], source: string | null) {
  try {
    upsert(await api.setArtwork(id, kind, source));
  } catch (e) {
    toast(translate("Could not change the artwork"), { tone: "danger", detail: errorText(e) });
  }
}

export async function fetchArtwork(id: string, overwrite: boolean) {
  try {
    upsert(await api.fetchArtwork(id, overwrite));
    toast(translate("Artwork updated"), { tone: "success" });
  } catch (e) {
    toast(translate("No artwork found"), { tone: "warning", detail: errorText(e) });
  }
}

/** Uses an image file as the window's backdrop. */
export async function setBackdropImage(source: string) {
  try {
    await writeSettings(() => api.setBackdropImage(source));
  } catch (e) {
    toast(translate("Could not use that image"), { tone: "danger", detail: errorText(e) });
  }
}

export async function saveSettings(patch: Partial<Settings>) {
  setStore("settings", patch);
  try {
    await writeSettings((saved) => api.saveSettings({ ...saved, ...patch }));
  } catch (e) {
    toast(translate("Could not save settings"), { tone: "danger", detail: errorText(e) });
  }
}

function writeSettings(save: (settings: Settings) => Promise<Settings>) {
  pendingSettingsWrites += 1;
  const write = settingsWrites.then(async () => {
    try {
      savedSettings = await save(savedSettings);
    } finally {
      pendingSettingsWrites -= 1;
      if (pendingSettingsWrites === 0) setStore("settings", savedSettings);
    }
  });
  // A failed write can be reported by its caller while later writes still use the last saved settings.
  settingsWrites = write.catch(() => {});
  return write;
}

function firstProblem(report: VerifyReport): string | undefined {
  const detail = report.checks.find((c) => c.status === "fail")?.detail ?? report.checks.find((c) => c.status === "warn")?.detail;
  return detail ? translateBackend(detail) : undefined;
}
