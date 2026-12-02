import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ArtworkKind,
  BaselineInfo,
  Bootstrap,
  FolderInspection,
  Game,
  GamePatch,
  SessionEvent,
  Settings,
  CrimsonLaunchOptions,
  CrimsonMode,
  CrimsonStatus,
  CrimsonKeymap,
  CrimsonControlEdit,
  CrimsonRun,
  CrimsonCacheStatus,
  TaskProgress,
  VerifyMode,
  VerifyReport,
  Artwork,
  SaveBackup,
  SaveLocation,
  ScanReport,
  ScanSummary,
  Runtime,
  Release,
} from "./types";
import { translate, translateBackend } from "./i18n";

/** Typed wrappers over the Rust commands in `src-tauri/src/commands.rs`. */
export const api = {
  bootstrap: () => invoke<Bootstrap>("bootstrap"),
  importCrimson: (path: string) => invoke<Game>("import_crimson", { path }),
  crimsonStatus: (id: string | null) => invoke<CrimsonStatus>("crimson_status", { id }),
  saveCrimsonLaunchOptions: (id: string, options: CrimsonLaunchOptions) =>
    invoke<Game>("crimson_save_launch_options", { id, options }),
  crimsonControls: (id: string | null) => invoke<CrimsonKeymap>("crimson_controls", { id }),
  saveCrimsonControls: (id: string, edit: CrimsonControlEdit) =>
    invoke<CrimsonKeymap>("crimson_save_controls", { id, edit }),
  crimsonRuns: (id: string) => invoke<CrimsonRun[]>("crimson_runs", { id }),
  crimsonCache: (id: string, action?: "start" | "startAll" | "pause", mode?: CrimsonMode) =>
    invoke<CrimsonCacheStatus>("crimson_cache", { id, action, mode }),
  openCrimsonLog: (id: string, runId: string) => invoke<void>("open_crimson_log", { id, runId }),
  crimsonStorySlots: (id: string) => invoke<number>("crimson_story_slots", { id }),
  findCrimsonSaves: (id: string) => invoke<Game>("find_crimson_saves", { id }),
  inspectFolder: (path: string) => invoke<FolderInspection>("inspect_folder", { path }),
  addGame: (
    game: { name: string; installDir: string; executable: string; launchArgs: string },
    detected: Artwork | null,
    scan: ScanSummary | null,
  ) => invoke<Game>("add_game", { game, detected, scan }),
  scanFolder: (path: string, taskId: string) => invoke<ScanReport>("scan_folder", { path, taskId }),
  updateGame: (id: string, patch: GamePatch) => invoke<Game>("update_game", { id, patch }),
  removeGame: (id: string) => invoke<void>("remove_game", { id }),
  setArtwork: (id: string, kind: ArtworkKind, source: string | null) =>
    invoke<Game>("set_artwork", { id, kind, source }),
  fetchArtwork: (id: string, overwrite: boolean) => invoke<Game>("fetch_artwork", { id, overwrite }),
  launch: (id: string, crimsonMode?: CrimsonMode) => invoke<number>("launch_game", { id, crimsonMode }),
  stop: (id: string) => invoke<void>("stop_game", { id }),
  verify: (id: string, mode: VerifyMode) => invoke<VerifyReport>("verify_game", { id, mode }),
  createBaseline: (id: string) => invoke<BaselineInfo | null>("create_baseline", { id }),
  deleteBaseline: (id: string) => invoke<void>("delete_baseline", { id }),
  baselineInfo: (id: string) => invoke<BaselineInfo | null>("baseline_info", { id }),
  cancelTask: (id: string) => invoke<void>("cancel_task", { id }),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  reveal: (id: string, target: "folder" | "executable" | "saves") => invoke<void>("reveal", { id, target }),
  scanGame: (id: string) => invoke<ScanReport>("scan_game", { id }),
  suggestSaveLocations: (id: string) => invoke<SaveLocation[]>("suggest_save_locations", { id }),
  listSaveBackups: (id: string) => invoke<SaveBackup[]>("list_save_backups", { id }),
  backupSaves: (id: string) => invoke<SaveBackup | null>("backup_saves", { id }),
  restoreSaves: (id: string, backupId: string) => invoke<void>("restore_saves", { id, backupId }),
  checkRuntimes: (id: string) => invoke<Runtime[]>("check_runtimes", { id }),
  installRuntime: (id: string, runtimeId: string) => invoke<void>("install_runtime", { id, runtimeId }),
  createShortcut: (id: string, place: "desktop" | "startMenu") => invoke<string>("create_shortcut", { id, place }),
  launchLink: (id: string) => invoke<string>("launch_link", { id }),
  takeLaunchRequest: () => invoke<string | null>("take_launch_request"),
  fetchDetails: (id: string) => invoke<Game>("fetch_details", { id }),
  setBackdropImage: (source: string) => invoke<Settings>("set_backdrop_image", { source }),
  setOffline: (id: string, offline: boolean) => invoke<Game>("set_offline", { id, offline }),
  openDataDir: () => invoke<void>("open_data_dir"),
  openLink: (url: string) => invoke<void>("open_link", { url }),
  fetchChangelog: () => invoke<Release[]>("fetch_changelog"),
};

export const events = {
  session: (handler: (e: SessionEvent) => void): Promise<UnlistenFn> =>
    listen<SessionEvent>("crimsonrun://session", (e) => handler(e.payload)),
  gameUpdated: (handler: (g: Game) => void): Promise<UnlistenFn> =>
    listen<Game>("crimsonrun://game-updated", (e) => handler(e.payload)),
  playRequest: (handler: (gameId: string) => void): Promise<UnlistenFn> =>
    listen<string>("crimsonrun://play-request", (e) => handler(e.payload)),
  scanFinished: (handler: (r: ScanReport) => void): Promise<UnlistenFn> =>
    listen<ScanReport>("crimsonrun://scan-finished", (e) => handler(e.payload)),
  taskProgress: (handler: (p: TaskProgress) => void): Promise<UnlistenFn> =>
    listen<TaskProgress>("crimsonrun://task-progress", (e) => handler(e.payload)),
};

/** A URL the webview can load for a file in CrimsonRun's artwork folder. */
export function fileUrl(path: string | null | undefined): string | undefined {
  return path ? convertFileSrc(path) : undefined;
}

/** Commands reject with a plain string; anything else gets a generic sentence. */
export function errorText(error: unknown): string {
  if (typeof error === "string") return translateBackend(error);
  if (error instanceof Error) return translateBackend(error.message);
  return translate("Something went wrong.");
}
