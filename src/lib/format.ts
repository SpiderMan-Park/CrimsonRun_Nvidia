import { language, translate } from "./i18n";

const relativeTime = {
  en: new Intl.RelativeTimeFormat("en", { numeric: "auto" }),
  "zh-CN": new Intl.RelativeTimeFormat("zh-CN", { numeric: "auto" }),
};

/** "3 minutes ago", "yesterday", "2 months ago". */
export function timeAgo(unixSeconds: number, now = Date.now() / 1000): string {
  const diff = unixSeconds - now;
  const abs = Math.abs(diff);
  const steps: [number, Intl.RelativeTimeFormatUnit][] = [
    [60, "second"],
    [3600, "minute"],
    [86400, "hour"],
    [604800, "day"],
    [2629800, "week"],
    [31557600, "month"],
    [Infinity, "year"],
  ];
  if (abs < 45) return translate("just now");
  const relative = relativeTime[language()];
  let divisor = 1;
  for (const [limit, unit] of steps) {
    if (abs < limit) return relative.format(Math.round(diff / divisor), unit);
    divisor = limit;
  }
  return relative.format(Math.round(diff / 31557600), "year");
}

/** "14h 22m", "38m", "under a minute". */
export function playtime(seconds: number): string {
  if (seconds > 0 && seconds < 60) return translate("under a minute");
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  if (hours <= 0) return translate("{minutes}m", { minutes: Math.max(0, minutes) });
  if (minutes === 0) return translate("{hours}h", { hours });
  return translate("{hours}h {minutes}m", { hours, minutes });
}

export function duration(ms: number): string {
  return ms < 1000
    ? translate("{duration} ms", { duration: ms })
    : translate("{duration} s", { duration: (ms / 1000).toFixed(1) });
}

/** Live session clock: "4:07" or "1:02:45". */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
}

const units = ["B", "KB", "MB", "GB", "TB"];

export function bytes(value: number): string {
  let n = value;
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)} ${units[i]}`;
}

const countUnits = {
  file: "个文件",
  "program file": "个程序文件",
  "affected file": "个受影响的文件",
  threat: "个威胁",
  variable: "个变量",
};

export function count(n: number, unit: keyof typeof countUnits): string {
  const locale = language();
  const label = locale === "zh-CN" ? countUnits[unit] : n === 1 ? unit : `${unit}s`;
  return `${n.toLocaleString(locale)} ${label}`;
}

export function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** The executable's path relative to the game folder, for display. Keeps the system's separators. */
export function relativeTo(root: string, path: string): string {
  const base = root.replace(/[\\/]+$/, "");
  const inside = path.toLowerCase().startsWith(base.toLowerCase()) && /[\\/]/.test(path.charAt(base.length));
  return inside ? path.slice(base.length + 1) : path;
}

export const archLabel: Record<string, string> = {
  x64: "x64",
  x86: "x86",
  arm64: "ARM64",
  arm: "ARM",
  universal: "Universal",
  unknown: "Unknown",
};
