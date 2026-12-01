import { translate } from "./i18n";
import type { CrimsonLaunchOptions, CrimsonMode, CrimsonStatus } from "./types";

const launchModeKey = (gameId: string) => `crimsonrun.crimson.mode.${gameId}`;

export function rememberedCrimsonMode(gameId: string): CrimsonMode {
  try {
    const mode = localStorage.getItem(launchModeKey(gameId))
      ?? localStorage.getItem("crimsonrun.scarlett.mode." + gameId);
    if (mode === "custom" || mode === "smooth" || mode === "native") return mode;
  } catch {
    // The application can still launch with its recommendation.
  }
  return "auto";
}

export function rememberCrimsonMode(gameId: string, mode: CrimsonMode) {
  if (!gameId) return;
  try {
    localStorage.setItem(launchModeKey(gameId), mode);
  } catch {
    // The choice still applies for this launcher session.
  }
}

export function recommendedCrimsonOptions(status: CrimsonStatus): CrimsonLaunchOptions {
  return status.recommendedMode === "smooth" ? status.smoothOptions : status.qualityOptions;
}

export function crimsonPlanLabel(options: CrimsonLaunchOptions): string {
  const console = translate(options.console === "seriesS" ? "Series S" : "Series X");
  const generation = translate(options.frameGeneration > 1 ? "{count}× frame generation" : "Frame generation off", {
    count: options.frameGeneration,
  });
  return [console, generation].join(" · ");
}

export function crimsonImageLabel(options: CrimsonLaunchOptions): string {
  if (options.console === "seriesS") return translate("In-game temporal upscaling");
  return translate(options.seriesXOutput === "dynamic1440"
    ? "1080–1440p dynamic · 1440p output" : "Original game output");
}
