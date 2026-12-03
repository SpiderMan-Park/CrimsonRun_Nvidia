// A demo backend for working on the interface in a plain browser (`bun run dev:web`).
// It is loaded only in development and only when Tauri is absent, so it never ships.

import { emit } from "@tauri-apps/api/event";
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { Bootstrap, Game, CrimsonStatus, CrimsonControlEdit, CrimsonKeymap, Settings, VerifyReport } from "../lib/types";
import { DEFAULT_LANGUAGE } from "../lib/i18n";
import changelog from "../../CHANGELOG.md?raw";
import { version as appVersion } from "../../package.json";

const now = Math.floor(Date.now() / 1000);
const day = 86400;

function game(id: string, name: string, extra: Partial<Game>): Game {
  return {
    id,
    name,
    installDir: `D:\\Games\\${name.replace(/\W+/g, "")}`,
    executable: `D:\\Games\\${name.replace(/\W+/g, "")}\\${name.replace(/\W+/g, "")}.exe`,
    launchArgs: "",
    workingDir: null,
    env: [],
    artwork: { banner: null, cover: null, logo: null, icon: null },
    favorite: false,
    addedAt: now - 40 * day,
    lastPlayed: null,
    playtimeSecs: 0,
    sessions: 0,
    lastVerification: null,
    saveDir: null,
    backupSaves: true,
    lastScan: null,
    tags: [],
    hidden: false,
    completed: false,
    history: [],
    profiles: [],
    activeProfile: null,
    details: null,
    showOnDiscord: true,
    offline: false,
    ...extra,
  };
}

/** Two weeks of believable sessions for the activity chart. */
function demoHistory() {
  const sessions: { start: number; end: number }[] = [];
  const lengths = [0, 1.6, 0.7, 0, 2.4, 1.1, 3.2, 0.5, 0, 1.9, 2.7, 0, 1.3, 0.8];
  lengths.forEach((hours, i) => {
    if (hours === 0) return;
    const start = now - (13 - i) * day - 20 * 3600 + 18 * 3600;
    sessions.push({ start, end: start + Math.round(hours * 3600) });
  });
  return sessions;
}

const games: Game[] = [
  game("nebula", "Nebula Drift", {
    favorite: true,
    lastPlayed: now - 2 * 3600,
    playtimeSecs: 51_720,
    sessions: 23,
    launchArgs: "-dx12 -windowed",
    saveDir: "C:/Users/you/Saved Games/Nebula Drift",
    lastScan: { at: now - 3 * day, status: "clean", threats: 0, filesScanned: 38 },
    tags: ["Ported", "Sci-fi"],
    history: demoHistory(),
    profiles: [
      { id: "dx11", name: "DX11", launchArgs: "-dx11", executable: null, env: [] },
      { id: "modded", name: "Modded", launchArgs: "-dx12 -mods", executable: null, env: [] },
    ],
    activeProfile: "dx11",
    details: {
      igdbId: 1,
      summary:
        "Pilot a salvaged freighter through a collapsing nebula, trading with drifting stations and outrunning the storm that follows you from system to system.",
      genres: ["Adventure", "Simulator", "Indie"],
      releaseDate: now - 400 * day,
      developer: "Lumen Works",
      timeToBeat: 21 * 3600,
      timeToComplete: 46 * 3600,
      url: null,
    },
    lastVerification: { at: now - 3 * 3600, mode: "full", status: "pass", filesChecked: 4_812, missing: 0, modified: 0, durationMs: 6_400 },
  }),
  game("hollow", "Hollow Meridian", { lastPlayed: now - 3 * day, playtimeSecs: 9_300, sessions: 6 }),
  game("ember", "Ember & Ash", {
    tags: ["Ported"],
    completed: true,
    lastPlayed: now - 9 * day,
    playtimeSecs: 132_000,
    sessions: 71,
    lastVerification: { at: now - 9 * day, mode: "quick", status: "warn", filesChecked: 1_220, missing: 0, modified: 2, durationMs: 380 },
  }),
  game("signal", "Signal Lost", { playtimeSecs: 0 }),
  game("tidal", "Tidal Engine", { lastPlayed: now - 30 * day, playtimeSecs: 4_100, sessions: 3 }),
  game("orbit", "Orbit Kitchen", { lastPlayed: now - 65 * day, playtimeSecs: 22_000, sessions: 14 }),
  game("paper", "Paper Kingdoms", { playtimeSecs: 600, sessions: 1, lastPlayed: now - 120 * day }),
];

const LANGUAGE_KEY = "crimsonrun.demo.language";

const defaultControls = [
  { id: "Forward", label: "Move forward / accelerate", chinese: "向前移动／车船加速", controller: "LS ↑", keys: ["W"] },
  { id: "A", label: "Jump or climb / confirm", chinese: "跳跃或攀爬／确认", controller: "A", keys: ["Shift", "Enter"] },
  { id: "B", label: "Rest or crouch / back", chinese: "休息或蹲下／返回", controller: "B", keys: ["R", "Backspace"] },
  { id: "X", label: "Melee", chinese: "近战", controller: "X", keys: ["Space"] },
  { id: "Y", label: "Enter vehicle / interact", chinese: "上下载具／互动", controller: "Y", keys: ["F"] },
  { id: "RB", label: "Cover / next tab", chinese: "掩护／下一标签", controller: "RB", keys: ["Q"] },
];
const demoControls = new Map<string, typeof defaultControls>();

function keymap(id: string): CrimsonKeymap {
  const game = games.find((item) => item.id === id && item.executable.endsWith("Crimson.exe"));
  return {
    unavailable: game ? null : "chooseFolder",
    configPath: game ? `${game.installDir}\\controller-bindings.ini` : null,
    warning: null,
    actions: structuredClone(demoControls.get(id) ?? defaultControls),
    supportedKeys: [..."ABCDEFGHIJKLMNOPQRSTUVWXYZ", "Space", "Tab", "Enter", "Backspace", "Shift", "Ctrl", "Esc", "Mouse1", "Mouse2", "Mouse3"],
  };
}

let settings: Settings = {
  language: localStorage.getItem(LANGUAGE_KEY) === "en" ? "en" : DEFAULT_LANGUAGE,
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

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function report(id: string, mode: "quick" | "full"): VerifyReport {
  return {
    gameId: id,
    mode,
    status: "pass",
    checks: [
      { id: "folder", title: "Game folder", detail: `D:\\Games\\${id}`, status: "pass" },
      { id: "executable", title: "Executable", detail: "NebulaDrift.exe · 64-bit x64", status: "pass" },
      { id: "files", title: "Game files", detail: "All 4,812 files are present and intact, checked against your baseline.", status: "pass" },
    ],
    issues: [],
    manifestSource: "baseline",
    filesChecked: 4812,
    bytesChecked: 68_000_000_000,
    missing: 0,
    modified: 0,
    durationMs: mode === "full" ? 6400 : 310,
    cancelled: false,
    at: Math.floor(Date.now() / 1000),
  };
}

export function installDemo() {
  mockWindows("main");
  mockIPC(
    async (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      const id = args.id as string;
      switch (cmd) {
        case "bootstrap":
          return {
            games: structuredClone(games), settings, running: [], dataDir: "C:\\Users\\you\\AppData\\Roaming\\CrimsonRun",
            hostArch: "x86_64", hostOs: "windows", startHidden: false, discordBuiltin: false,
            repository: null, updatesConfigured: false,
            crimsonGameId: games.find((item) => item.executable.endsWith("Crimson.exe"))?.id ?? null,
            adjacentCrimson: false, embeddedEngine: true, embeddedNvidia: true, embeddedWebview: true,
          } satisfies Bootstrap;
        case "crimson_status": {
          const baseOptions = {
            console: "seriesS",
            seriesXOutput: "dynamic1440",
            frameGeneration: 2,
            mfgUnlocker: false,
            frameRateLimit: 0,
            borderless: false,
            mouseInvertY: false,
          } as const;
          const demo = games.find((item) => item.id === id && item.executable.endsWith("Crimson.exe"));
          const saved = demo?.crimsonLaunchOptions;
          const preferences = (cap: number) => ({
            ...baseOptions, tuning: saved?.tuning, borderless: saved?.borderless ?? false,
            mouseInvertY: saved?.mouseInvertY ?? false, frameGeneration: 1,
            frameRateLimit: saved?.tuning?.autoLimit === false ? saved.frameRateLimit : cap,
          });
          return {
            hardware: {
              gpu: { name: "NVIDIA GeForce RTX 5060", budgetBytes: 6.4 * 1024 ** 3, dedicatedBytes: 8 * 1024 ** 3, frameGenerationLimit: 6 },
              cpuName: "Intel Core i7-14700F",
              logicalCores: 28,
              memoryBytes: 64 * 1024 ** 3, availableBytes: 31 * 1024 ** 3, commitBytes: 25 * 1024 ** 3,
              display: { width: 2560, height: 1440, refreshHz: 60 },
            },
            requirements: { blockers: [], lowVram: false, lowSystemMemory: false },
            executable: demo?.executable ?? null,
            banner: null,
            lastGood: null,
            missingGameFiles: [],
            missingRuntimeFiles: [],
            frameGenerationAvailable: !!demo,
            frameGenerationSupported: true,
            frameGenerationLimit: 6,
            customOptionsAvailable: !!demo,
            presets: {
              low: { ...preferences(30) },
              medium: { ...preferences(40), console: "seriesX", seriesXOutput: "performance1080" },
              high: { ...preferences(60), console: "seriesX", ...saved?.tuning?.highPreset },
            },
            recommendedMode: "low",
            reason: "smallGpu",
          } satisfies CrimsonStatus;
        }
        case "crimson_save_launch_options": {
          const index = games.findIndex((game) => game.id === id);
          const stored = games[index];
          if (!stored) throw new Error("Game not found.");
          const updated = { ...stored, crimsonLaunchOptions: args.options as Game["crimsonLaunchOptions"] };
          games[index] = updated;
          return structuredClone(updated);
        }
        case "crimson_controls":
          return keymap(id);
        case "crimson_save_controls": {
          const edit = args.edit as CrimsonControlEdit;
          const updated = keymap(id);
          if (edit.kind === "reset") demoControls.delete(id);
          else {
            const row = updated.actions.find((item) => item.id === edit.input);
            if (!row) throw new Error("Unknown controller input.");
            if (edit.kind === "assign") row.keys[edit.index] = edit.key;
            else row.keys.splice(1, 1);
            demoControls.set(id, updated.actions);
          }
          return keymap(id);
        }
        case "crimson_cache":
          return { phase: "idle", lines: [] };
        case "crimson_runs":
          return [];
        case "import_crimson": {
          const installDir = args.path as string;
          const executable = installDir.replace(/[\\/]+$/, "") + "\\Crimson.exe";
          const existing = games.find((item) => item.executable === executable);
          if (existing) return existing;
          const entry = game(crypto.randomUUID(), "Grand Theft Auto VI", {
            installDir, executable, backupSaves: true,
            saveDir: "C:\\Users\\you\\AppData\\Local\\crimson\\data\\7952987A\\saves",
          });
          games.push(entry);
          return entry;
        }
        case "save_settings":
          settings = args.settings as Settings;
          localStorage.setItem(LANGUAGE_KEY, settings.language);
          return settings;
        case "update_game": {
          const g = games.find((x) => x.id === id);
          if (g) Object.assign(g, args.patch);
          return g;
        }
        case "baseline_info":
          return id === "nebula" ? { files: 4812, totalBytes: 68_000_000_000, generatedAt: now - 12 * day, shipped: false } : null;
        case "launch_game":
          await sleep(700);
          void emit("crimsonrun://session", { state: "running", gameId: id, startedAt: Math.floor(Date.now() / 1000) });
          return Math.floor(Date.now() / 1000);
        case "stop_game":
          void emit("crimsonrun://session", { state: "exited", gameId: id, seconds: 75, exitCode: 0, game: games.find((g) => g.id === id) });
          return null;
        case "verify_game": {
          for (let i = 1; i <= 10; i++) {
            await sleep(120);
            void emit("crimsonrun://task-progress", {
              gameId: id,
              task: "verify",
              progress: { doneFiles: i * 481, totalFiles: 4812, doneBytes: i * 6.8e9, totalBytes: 6.8e10 },
            });
          }
          return report(id, args.mode as "quick" | "full");
        }
        case "scan_game": {
          for (let i = 1; i <= 6; i++) {
            await sleep(150);
            void emit("crimsonrun://task-progress", {
              gameId: id,
              task: "scan",
              progress: { doneFiles: i * 6, totalFiles: 38, doneBytes: i * 4e7, totalBytes: 2.4e8 },
            });
          }
          const scanned = {
            gameId: id,
            status: "clean",
            engine: "Windows antivirus (AMSI)",
            filesScanned: 38,
            bytesScanned: 2.4e8,
            skipped: 0,
            threats: [],
            message: null,
            durationMs: 900,
            at: Math.floor(Date.now() / 1000),
          };
          const g = games.find((x) => x.id === id);
          if (g) g.lastScan = { at: scanned.at, status: "clean", threats: 0, filesScanned: 38 };
          if (g) void emit("crimsonrun://game-updated", g);
          void emit("crimsonrun://scan-finished", scanned);
          return scanned;
        }
        case "crimson_story_slots": return 0;
        case "list_save_backups":
          return id === "nebula"
            ? [
                { id: "2", at: now - 2 * 3600, reason: "afterSession", files: 6, bytes: 2_400_000 },
                { id: "1", at: now - 3 * day, reason: "beforeLaunch", files: 5, bytes: 2_100_000 },
              ]
            : [];
        case "suggest_save_locations":
          return [{ path: "C:/Users/you/Saved Games/Nebula Drift", files: 6, modified: now - 2 * 3600 }];
        case "backup_saves":
          return { id: "3", at: Math.floor(Date.now() / 1000), reason: "manual", files: 6, bytes: 2_400_000 };
        case "restore_saves":
          await sleep(400);
          return null;
        case "fetch_details":
          await sleep(600);
          return games.find((g) => g.id === id);
        case "set_offline": {
          await sleep(600);
          const g = games.find((x) => x.id === id);
          if (g) g.offline = args.offline as boolean;
          return g;
        }
        case "check_runtimes":
          // Ember & Ash shows the missing-runtime dialog.
          return id === "ember"
            ? [
                {
                  id: "vc2015-x64",
                  name: "Visual C++ 2015–2022 (x64)",
                  missing: ["vcruntime140.dll", "msvcp140.dll"],
                  installed: false,
                  installer: "D:/Games/EmberAsh/_CommonRedist/vcredist/2022/VC_redist.x64.exe",
                  download: "https://aka.ms/vs/17/release/vc_redist.x64.exe",
                },
                {
                  id: "directx",
                  name: "DirectX End-User Runtime (June 2010)",
                  missing: ["d3dx9_43.dll"],
                  installed: false,
                  installer: null,
                  download: "https://www.microsoft.com/en-us/download/details.aspx?id=35",
                },
              ]
            : [];
        case "fetch_changelog":
          await sleep(700);
          return [{ version: appVersion, name: "CrimsonRun", notes: changelog, url: "", publishedAt: null, prerelease: false }];
        case "launch_link":
          return `crimsonrun://play/${id}`;
        case "take_launch_request":
          return null;
        case "plugin:window|is_maximized":
          return false;
        case "plugin:app|version":
          return appVersion;
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}
