import { translate } from "./i18n";
import type { Game, CrimsonLaunchOptions, CrimsonMode, CrimsonStatus } from "./types";

const sessionModes = new Map<string, CrimsonMode>();
const launchModeKey = (gameId: string) => `crimsonrun.crimson.mode.${gameId}`;

export function rememberedCrimsonMode(gameId: string): CrimsonMode {
  const session = sessionModes.get(gameId);
  if (session) return session;
  try {
    const mode = localStorage.getItem(launchModeKey(gameId))
      ?? localStorage.getItem("crimsonrun.scarlett.mode." + gameId);
    // Old presets carried incompatible GPU defaults. Refresh the recommendation.
    if (mode === "custom" || mode === "low" || mode === "medium" || mode === "high") return mode;
  } catch {
    // The application can still launch with its recommendation.
  }
  return "auto";
}

export function rememberCrimsonMode(gameId: string, mode: CrimsonMode) {
  if (!gameId) return;
  sessionModes.set(gameId, mode);
  try {
    localStorage.setItem(launchModeKey(gameId), mode);
  } catch {
    // The choice still applies for this launcher session.
  }
}

export function selectedCrimsonMode(game: Game): CrimsonMode {
  const choice = rememberedCrimsonMode(game.id);
  return choice === "custom" && !game.crimsonLaunchOptions ? "auto" : choice;
}

export function recommendedCrimsonOptions(status: CrimsonStatus): CrimsonLaunchOptions {
  const id = status.recommendedMode;
  return status.presets[id];
}

export function crimsonPlanLabel(options: CrimsonLaunchOptions): string {
  const console = translate(options.console === "seriesS" ? "Series S" : "Series X");
  const generation = translate(options.frameGeneration > 1 ? "{count}× frame generation" : "Frame generation off", {
    count: options.frameGeneration,
  });
  return [console, generation].join(" · ");
}

export function crimsonImageLabel(options: CrimsonLaunchOptions): string {
  if (options.frameGeneration > 1) return translate("DLSS Quality · {output}", {
    output: options.console === "seriesS" || options.seriesXOutput === "performance1080" ? "1080p"
      : options.seriesXOutput === "dynamic1440" ? "1440p" : translate("Original game output"),
  });
  if (options.console === "seriesS") return translate("In-game temporal upscaling");
  switch (options.seriesXOutput) {
    case "performance1080": return translate("1080p output target");
    case "dynamic1440": return translate("1080–1440p dynamic · 1440p output");
    case "original": return translate("Original game output");
  }
}

export function crimsonModeLabel(mode: CrimsonMode): string {
  const names = { auto: "Automatic", custom: "Custom", low: "Low", medium: "Medium", high: "High" } as const;
  return translate(names[mode]);
}

export function crimsonTextureLabel(options: CrimsonLaunchOptions, highPreset: boolean): string {
  return translate(highPreset ? "Full textures" : options.console === "seriesS" ? "Half-size textures"
    : options.seriesXOutput === "performance1080" ? "Medium textures" : "Full textures");
}
