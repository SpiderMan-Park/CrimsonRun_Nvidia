// Mirrors of the Rust types the commands return (serde, camelCase).

export type Arch = "x86" | "x64" | "arm64" | "arm" | "universal" | "unknown";
export type HostSupport = "native" | "emulated" | "unsupported" | "compat";
export type CheckStatus = "info" | "pass" | "warn" | "fail";
export type VerifyMode = "quick" | "full";
export type ArtworkKind = "banner" | "cover" | "logo" | "icon";
export type LaunchBehavior = "keepOpen" | "minimize" | "hide";
export type LibrarySort = "recent" | "name" | "playtime";
export type Backdrop = "none" | "aurora" | "game" | "custom";
export type Accent = "blue" | "violet" | "pink" | "green" | "orange" | "white";

export interface Artwork {
  banner: string | null;
  cover: string | null;
  logo: string | null;
  icon: string | null;
}

export interface EnvVar {
  key: string;
  value: string;
}

export interface VerificationSummary {
  at: number;
  mode: VerifyMode;
  status: CheckStatus;
  filesChecked: number;
  missing: number;
  modified: number;
  durationMs: number;
}

export interface Game {
  id: string;
  name: string;
  installDir: string;
  executable: string;
  launchArgs: string;
  workingDir: string | null;
  env: EnvVar[];
  crimsonLaunchOptions?: CrimsonLaunchOptions;
  artwork: Artwork;
  favorite: boolean;
  addedAt: number;
  lastPlayed: number | null;
  playtimeSecs: number;
  sessions: number;
  lastVerification: VerificationSummary | null;
  saveDir: string | null;
  backupSaves: boolean;
  lastScan: ScanSummary | null;
  tags: string[];
  hidden: boolean;
  completed: boolean;
  history: PlaySession[];
  profiles: LaunchProfile[];
  activeProfile: string | null;
  details: GameDetails | null;
  showOnDiscord: boolean;
  offline: boolean;
}

export interface PlaySession {
  start: number;
  end: number;
}

export interface LaunchProfile {
  id: string;
  name: string;
  launchArgs: string;
  executable: string | null;
  env: EnvVar[];
}

export interface GameDetails {
  igdbId: number | null;
  summary: string | null;
  genres: string[];
  releaseDate: number | null;
  developer: string | null;
  timeToBeat: number | null;
  timeToComplete: number | null;
  url: string | null;
}

export type ScanStatus = "clean" | "threats" | "unavailable" | "cancelled";

export interface ScanSummary {
  at: number;
  status: ScanStatus;
  threats: number;
  filesScanned: number;
}

export interface ScanReport {
  gameId: string;
  status: ScanStatus;
  engine: string;
  filesScanned: number;
  bytesScanned: number;
  skipped: number;
  threats: { path: string; name: string | null }[];
  message: string | null;
  durationMs: number;
  at: number;
}

export type BackupReason = "beforeLaunch" | "afterSession" | "manual" | "beforeRestore";

export interface SaveBackup {
  id: string;
  at: number;
  reason: BackupReason;
  files: number;
  bytes: number;
}

export interface SaveLocation {
  path: string;
  files: number;
  modified: number | null;
  fromDatabase: boolean;
}

export interface GamePatch {
  name?: string;
  executable?: string;
  launchArgs?: string;
  workingDir?: string | null;
  env?: EnvVar[];
  favorite?: boolean;
  saveDir?: string | null;
  backupSaves?: boolean;
  tags?: string[];
  hidden?: boolean;
  completed?: boolean;
  profiles?: LaunchProfile[];
  activeProfile?: string | null;
  showOnDiscord?: boolean;
}

export type Language = "en" | "zh-CN";

export interface Settings {
  language: Language;
  launchBehavior: LaunchBehavior;
  restoreOnExit: boolean;
  verifyBeforeLaunch: boolean;
  checkForUpdates: boolean;
  librarySort: LibrarySort;
  autoArtwork: boolean;
  steamgriddbKey: string;
  reduceMotion: boolean;
  scanNewGames: boolean;
  winePath: string;
  saveDatabase: boolean;
  cloudBackupDir: string;
  discordPresence: boolean;
  discordAppId: string;
  closeToTray: boolean;
  startWithSystem: boolean;
  globalShortcut: string;
  igdbClientId: string;
  igdbClientSecret: string;
  backdrop: Backdrop;
  backdropImage: string;
  backdropStrength: number;
  accent: Accent;
  launchAnimation: boolean;
  welcomeSeen: boolean;
}

export interface Runtime {
  id: string;
  name: string;
  missing: string[];
  installed: boolean;
  installer: string | null;
  download: string | null;
}

export interface RunningGame {
  gameId: string;
  startedAt: number;
}

export interface Bootstrap {
  games: Game[];
  settings: Settings;
  running: RunningGame[];
  dataDir: string;
  hostArch: string;
  hostOs: string;
  repository: string | null;
  updatesConfigured: boolean;
  startHidden: boolean;
  discordBuiltin: boolean;
  crimsonGameId: string | null;
  adjacentCrimson: boolean;
  embeddedEngine: boolean;
  embeddedNvidia: boolean;
  embeddedWebview: boolean;
}

export type CrimsonTier = "low" | "medium" | "high";
export type CrimsonPreset = CrimsonTier;
export type CrimsonMode = "auto" | CrimsonPreset | "custom";
export type CrimsonLaunchOptions = {
  console: "seriesS" | "seriesX";
  seriesXOutput: "performance1080" | "dynamic1440" | "original";
  frameGeneration: number;
  mfgUnlocker?: boolean;
  frameRateLimit: number;
  borderless: boolean;
  tuning?: {
    hud: number;
    sharpen: number;
    shadowLift: number;
    vehicleCenter: boolean;
    mapSpeed: number;
    mouseSpeed: number;
    autoLimit: boolean;
    highPreset?: { console: CrimsonLaunchOptions["console"]; frameGeneration: number };
  };
  mouseInvertY: boolean;
};

export interface CrimsonStatus {
  hardware: {
    gpu: { name: string; dedicatedBytes: number; budgetBytes: number | null; frameGenerationLimit: number } | null;
    cpuName: string | null;
    logicalCores: number;
    memoryBytes: number;
    availableBytes: number | null;
    commitBytes: number | null;
    display: { width: number; height: number; refreshHz: number | null } | null;
  };
  requirements: {
    blockers: ("avx2" | "direct3d12" | "shaderModel66" | "meshShaders")[];
    lowVram: boolean;
    lowSystemMemory: boolean;
  };
  executable: string | null;
  banner: string | null;
  lastGood: { mode: CrimsonPreset; at: number } | null;
  missingGameFiles: string[];
  missingRuntimeFiles: string[];
  frameGenerationAvailable: boolean;
  frameGenerationSupported: boolean;
  frameGenerationLimit: number;
  customOptionsAvailable: boolean;
  presets: Record<CrimsonTier, CrimsonLaunchOptions>;
  recommendedMode: CrimsonPreset;
  reason: "incomplete" | "smallGpu" | "budget" | "hostLimit" | "memoryPressure" | "displaySize" | "midRange" | "ampleResources" | "measured" | "recentSlow" | "recentFailure";
}

export interface CrimsonKey {
  id: string;
  label: string;
  chinese: string;
  controller: string;
  keys: string[];
}

export interface CrimsonKeymap {
  unavailable: "chooseFolder" | "compatibility" | null;
  configPath: string | null;
  warning: string | null;
  actions: CrimsonKey[];
  supportedKeys: string[];
}

export type CrimsonControlEdit =
  | { kind: "assign"; input: string; index: number; key: string }
  | { kind: "removeAlternate"; input: string }
  | { kind: "reset" };

export type CrimsonStage = "checking" | "starting" | "preparing" | "loading" | "rendering";
export interface CrimsonStartupProgress {
  stage: CrimsonStage;
  setup: { kind: "nvidia" } | null;
  notice: string | null;
  plannedMode: Exclude<CrimsonMode, "auto"> | null;
  plannedOptions: CrimsonLaunchOptions | null;
  cachedShaders: number | null;
  reusedShaders: boolean;
  preparingPipelines: boolean;
  shaderFallback: boolean;
  lines: string[];
}

export type CrimsonOutcome = "active" | "completed" | "failed" | "stopped" | "interrupted" | "imported";

export interface CrimsonCacheStatus {
  progress?: {
    stage: "starting" | "shaders" | "archive" | "pipelines" | "library";
    counts: [number, number] | null;
    available: [number, number] | null;
  } | null;
  cachedShaders?: number | null;
  archivePipelines?: [number, number] | null;
  skippedShaders?: number | null;
  full?: boolean;
  options?: CrimsonLaunchOptions | null;
  phase: "idle" | "running" | "completed" | "paused" | "failed";
  lines: string[];
}

export interface CrimsonRun {
  id: string;
  gameId: string;
  at: number;
  endedAt: number | null;
  mode: Exclude<CrimsonMode, "auto"> | null;
  options: CrimsonLaunchOptions | null;
  adapter: string | null;
  stage: CrimsonStage;
  outcome: CrimsonOutcome;
  error: string | null;
  exitCode: number | null;
  hasLog: boolean;
  metrics: {
    frames: number;
    seconds: number;
    renderFps: number | null;
    p95Ms: number | null;
    maxMs: number | null;
    longFrames: number;
    vramMib: number | null;
    estimatedDisplayFps: number | null;
    frameGenerationMultiplier: number | null;
    frameGenerationWarming: boolean;
    waitingForNativeFps?: boolean;
  };
}

/** Release notes for one version of CrimsonRun. */
export interface Release {
  version: string;
  name: string;
  notes: string;
  url: string;
  publishedAt: string | null;
  prerelease: boolean;
}

export type NoteLevel = "info" | "warn" | "error";

export interface ExecutableCandidate {
  path: string;
  relative: string;
  size: number;
  format: "pe" | "elf" | "machO" | "appBundle" | "script" | "batch" | null;
  arch: Arch | null;
  subsystem: "gui" | "console" | "other" | null;
  problem: "unreadable" | "notExecutable" | null;
  host: HostSupport | null;
  runnable: boolean;
  score: number;
}

export interface FolderInspection {
  root: string;
  suggestedName: string;
  candidates: ExecutableCandidate[];
  package: "microsoftGdk" | "msix" | "xboxContainer" | "steam" | null;
  artwork: Artwork;
  hasManifest: boolean;
  fileCount: number;
  totalBytes: number;
  notes: { level: NoteLevel; text: string }[];
}

export interface Check {
  id: string;
  title: string;
  detail: string;
  status: CheckStatus;
}

export interface FileIssue {
  path: string;
  kind: "missing" | "sizeMismatch" | "hashMismatch" | "unreadable";
  optional: boolean;
}

export interface VerifyReport {
  gameId: string;
  mode: VerifyMode;
  status: CheckStatus;
  checks: Check[];
  issues: FileIssue[];
  manifestSource: "gameFolder" | "baseline" | null;
  filesChecked: number;
  bytesChecked: number;
  missing: number;
  modified: number;
  durationMs: number;
  cancelled: boolean;
  at: number;
}

export interface BaselineInfo {
  files: number;
  totalBytes: number;
  generatedAt: number | null;
  shipped: boolean;
}

export interface Progress {
  doneFiles: number;
  totalFiles: number;
  doneBytes: number;
  totalBytes: number;
}

export interface TaskProgress {
  gameId: string;
  task: "verify" | "baseline" | "scan";
  progress: Progress;
  /** The task ended; its progress bar goes away. */
  done?: boolean;
}

export type SessionEvent =
  | { state: "startup"; gameId: string; progress: CrimsonStartupProgress }
  | { state: "running"; gameId: string; startedAt: number }
  | {
      state: "exited";
      gameId: string;
      seconds: number;
      exitCode: number | null;
      exitHint: string | null;
      startupError: string | null;
      backupError?: string | null;
      stopped: boolean;
      game: Game | null;
    };
