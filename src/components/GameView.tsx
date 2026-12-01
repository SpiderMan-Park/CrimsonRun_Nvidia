import {
  Check,
  ChevronDown,
  CircleCheck,
  Flag,
  WifiOff,
  CircleX,
  Fingerprint,
  Info,
  Play,
  ScanSearch,
  ShieldAlert,
  ShieldCheck,
  ShieldX,
  Square,
  TriangleAlert,
} from "./icons";
import { createMemo, createResource, createSignal, For, Match, onCleanup, Show, Switch } from "solid-js";
import { api, fileUrl } from "../lib/api";
import { generatedArt } from "../lib/art";
import { bytes, clock, count, duration, playtime, relativeTo, timeAgo } from "../lib/format";
import {
  cancelTask,
  launch,
  patchGame,
  recordBaseline,
  scan,
  scanReports,
  setDialog,
  stop,
  store,
  verify,
} from "../lib/store";
import type { CheckStatus, Game, VerifyReport } from "../lib/types";
import { ActivityPanel } from "./ActivityPanel";
import { DetailsPanel } from "./DetailsPanel";
import { FadeImage } from "./GameArt";
import { LocalStatus } from "./LocalStatus";
import { SavesPanel } from "./SavesPanel";
import { Button } from "./ui/Button";
import { Menu } from "./ui/Menu";
import { Progress, Spinner } from "./ui/Spinner";
import { language, type Message, translate, translateBackend } from "../lib/i18n";

export function GameView(props: { game: Game }) {
  const game = () => props.game;
  const [now, setNow] = createSignal(Date.now() / 1000);
  const timer = setInterval(() => setNow(Date.now() / 1000), 1000);
  onCleanup(() => clearInterval(timer));

  return (
    <div class="game page-enter">
      <Hero game={game()} now={now()} />
      <div class="game-body">
        <StatsPanel game={game()} />
        <Show when={game().details}>{(d) => <DetailsPanel details={d()} />}</Show>
        <ActivityPanel game={game()} />
        <FilesPanel game={game()} />
        <SavesPanel game={game()} />
        <LaunchPanel game={game()} />
      </div>
    </div>
  );
}

function Hero(props: { game: Game; now: number }) {
  const g = () => props.game;
  const startedAt = () => store.running[g().id];

  return (
    <section class="hero" aria-label={g().name}>
      <div class="hero-art" style={{ background: generatedArt(g().name, 1.35) }}>
        <FadeImage src={fileUrl(g().artwork.banner ?? g().artwork.cover)} class="hero-image" />
      </div>
      <div class="hero-scrim" />
      <div class="hero-content">
        <Show
          when={g().artwork.logo}
          fallback={<h1 class="hero-title">{g().name}</h1>}
        >
          <h1 class="hero-logo-wrap">
            <FadeImage
              src={fileUrl(g().artwork.logo)}
              alt={g().name}
              class="hero-logo"
              fallback={<span class="hero-title">{g().name}</span>}
            />
          </h1>
        </Show>

        <div class="hero-meta">
          <Show when={g().completed}>
            <span class="chip" data-tone="pass">
              <Flag />
              {translate("Finished")}
            </span>
          </Show>
          <Show when={g().offline}>
            <span class="chip">
              <WifiOff />
              {translate("Offline")}
            </span>
          </Show>
          <Show when={g().lastScan?.status === "threats"}>
            <span class="chip" data-tone="fail">
              <ShieldX />
              {translate("Threats found")}
            </span>
          </Show>
        </div>

        <div class="hero-actions">
          <Switch>
            <Match when={startedAt()}>
              {(at) => (
                <>
                  <div class="play-btn is-running" role="status">
                    <span class="play-pulse" aria-hidden="true" />
                    <span>{translate("Playing")}</span>
                    <span class="play-clock">{clock(props.now - at())}</span>
                  </div>
                  <Button variant="glass" size="lg" icon={<Square />} onClick={() => void stop(g().id)}>
                    {translate("Stop")}
                  </Button>
                </>
              )}
            </Match>
            <Match when={true}>
              <div class="play-group" data-split={g().profiles.length > 0 || undefined}>
                <button
                  type="button"
                  class="play-btn"
                  disabled={store.launching[g().id]}
                  onClick={() => void launch(g().id)}
                  data-autofocus
                >
                  <Show when={store.launching[g().id]} fallback={<Play class="play-icon" />}>
                    <Spinner size={18} />
                  </Show>
                  <span>{store.launching[g().id] ? translate("Starting") : translate("Play")}</span>
                </button>
                <Show when={g().profiles.length > 0}>
                  <Menu
                    align="start"
                    items={() => [
                      {
                        label: translate("Standard"),
                        icon: g().activeProfile ? <span class="menu-icon-space" /> : <Check />,
                        onSelect: () => void patchGame(g().id, { activeProfile: null }),
                      },
                      ...g().profiles.map((profile) => ({
                        label: profile.name,
                        icon: g().activeProfile === profile.id ? <Check /> : <span class="menu-icon-space" />,
                        onSelect: () => void patchGame(g().id, { activeProfile: profile.id }),
                      })),
                    ]}
                    trigger={(p) => (
                      <button type="button" class="play-profile" aria-label={translate("Launch profile")} {...p}>
                        <span>{g().profiles.find((x) => x.id === g().activeProfile)?.name ?? translate("Standard")}</span>
                        <ChevronDown />
                      </button>
                    )}
                  />
                </Show>
              </div>
            </Match>
          </Switch>

          <LocalStatus game={g()} />
        </div>
      </div>
    </section>
  );
}

const statusText: Record<CheckStatus, Message> = {
  pass: "Verified",
  info: "Verified",
  warn: "Needs attention",
  fail: "Problems found",
};

function StatusChip(props: { status: CheckStatus; at: number }) {
  return (
    <span class="chip" data-tone={props.status} title={translate("Checked {time}", { time: timeAgo(props.at) })}>
      <StatusIcon status={props.status} />
      {translate(statusText[props.status])}
    </span>
  );
}

function StatusIcon(props: { status: CheckStatus }) {
  return (
    <Switch>
      <Match when={props.status === "pass"}>
        <CircleCheck class="status-icon" data-tone="pass" />
      </Match>
      <Match when={props.status === "warn"}>
        <TriangleAlert class="status-icon" data-tone="warn" />
      </Match>
      <Match when={props.status === "fail"}>
        <CircleX class="status-icon" data-tone="fail" />
      </Match>
      <Match when={props.status === "info"}>
        <Info class="status-icon" data-tone="info" />
      </Match>
    </Switch>
  );
}

export function FilesPanel(props: { game: Game; embedded?: boolean }) {
  const id = () => props.game.id;
  const task = () => store.tasks[id()];
  const report = () => store.reports[id()];
  const [baseline, { refetch }] = createResource(id, (gameId) => api.baselineInfo(gameId).catch(() => null));

  const progress = createMemo(() => {
    const p = task()?.progress;
    if (!p) return null;
    if (p.totalBytes > 0) return p.doneBytes / p.totalBytes;
    if (p.totalFiles > 0) return p.doneFiles / p.totalFiles;
    return null;
  });

  const summary = () => {
    const v = props.game.lastVerification;
    if (!v) return translate("Not checked yet. A quick check takes seconds; a full check reads every byte.");
    const kind = v.mode === "full" ? translate("Full check") : translate("Quick check");
    const files = v.filesChecked > 0 ? ` · ${count(v.filesChecked, "file")}` : "";
    return `${kind} ${timeAgo(v.at)}${files} · ${duration(v.durationMs)}`;
  };

  const record = async () => {
    const info = await recordBaseline(id());
    if (info) void refetch();
  };

  return (
    <section class="panel panel-files" aria-labelledby={props.embedded ? undefined : "files-title"}>
      <header class="panel-header">
        <div class="panel-heading">
          <Show when={!props.embedded}>
            <h2 id="files-title" class="panel-title">{translate("Game files")}</h2>
          </Show>
          <p class="panel-subtitle">{summary()}</p>
        </div>
        <Show when={props.game.lastVerification} fallback={<span class="chip">{translate("Not verified")}</span>}>
          {(v) => <StatusChip status={v().status} at={v().at} />}
        </Show>
      </header>

      <Show when={task()}>
        {(t) => (
          <div class="task">
            <div class="task-row">
              <span class="task-label">
                <Spinner size={14} />
                {{ baseline: translate("Recording baseline"), verify: translate("Checking files"), scan: translate("Scanning for viruses") }[t().task]}
                <Show when={t().progress.totalFiles > 0}>
                  {" · "}
                  {translate("{done} of {total}", {
                    done: t().progress.doneFiles.toLocaleString(language()),
                    total: count(t().progress.totalFiles, "file"),
                  })}
                </Show>
                <Show when={t().progress.totalBytes > 0}>
                  {" · "}
                  {translate("{done} of {total}", {
                    done: bytes(t().progress.doneBytes),
                    total: bytes(t().progress.totalBytes),
                  })}
                </Show>
              </span>
              <Button variant="ghost" size="sm" onClick={() => void cancelTask(id())}>
                {translate("Cancel")}
              </Button>
            </div>
            <Progress value={progress()} />
          </div>
        )}
      </Show>

      <Show when={!task() && report()}>{(r) => <CheckResult report={r()} />}</Show>

      <div class="baseline">
        <Fingerprint class="baseline-icon" />
        <div class="baseline-copy">
          <Show
            when={baseline()}
            fallback={
              <>
                <span class="baseline-title">{translate("No baseline yet")}</span>
                <span class="baseline-detail">
                  {translate("Record one while the game works. Later checks then catch every missing or changed file.")}
                </span>
              </>
            }
          >
            {(b) => (
              <>
                <span class="baseline-title">{b().shipped ? translate("Manifest from the game folder") : translate("Baseline recorded")}</span>
                <span class="baseline-detail">
                  {count(b().files, "file")} · {bytes(b().totalBytes)}
                  <Show when={b().generatedAt}>{(at) => <> · {timeAgo(at())}</>}</Show>
                </span>
              </>
            )}
          </Show>
        </div>
      </div>

      <VirusRow game={props.game} busy={!!task()} />

      <footer class="panel-actions">
        <Button icon={<ShieldCheck />} disabled={!!task()} onClick={() => void verify(id(), "quick")}>
          {translate("Quick check")}
        </Button>
        <Button icon={<ScanSearch />} disabled={!!task() || !baseline()} onClick={() => void verify(id(), "full")}>
          {translate("Full check")}
        </Button>
        <Show when={!baseline()?.shipped}>
          <Button variant="ghost" icon={<Fingerprint />} disabled={!!task()} onClick={() => void record()}>
            {baseline() ? translate("Record again") : translate("Record baseline")}
          </Button>
        </Show>
      </footer>
    </section>
  );
}

/** The outcome of a check: one calm line when all is well, the problems when it is not. */
function CheckResult(props: { report: VerifyReport }) {
  const [open, setOpen] = createSignal(false);
  const [showIssues, setShowIssues] = createSignal(false);
  const problems = () => props.report.checks.filter((c) => c.status === "warn" || c.status === "fail");
  const shown = () => (open() ? props.report.checks : problems());
  const headline = () => {
    const n = props.report.checks.length;
    if (props.report.status === "fail") return translate("Problems found");
    if (props.report.status === "warn") return translate("Some checks need attention");
    return translate("All {count} checks passed", { count: n });
  };

  return (
    <div class="check-result" data-tone={props.report.status}>
      <div class="check-summary">
        <StatusIcon status={props.report.status} />
        <span class="check-summary-title">{headline()}</span>
        <button type="button" class="check-toggle" onClick={() => setOpen((v) => !v)} aria-expanded={open()}>
          {open() ? translate("Hide details") : problems().length ? translate("Show all") : translate("Details")}
        </button>
      </div>
      <Show when={shown().length > 0}>
        <ul class="checks">
          <For each={shown()}>
            {(check) => (
              <li class="check">
                <StatusIcon status={check.status} />
                <div class="check-copy">
                  <span class="check-title">{translateBackend(check.title)}</span>
                  <span class="check-detail">{translateBackend(check.detail)}</span>
                </div>
              </li>
            )}
          </For>
          <Show when={props.report.issues.length > 0}>
            <li class="issues">
              <button
                type="button"
                class="issues-toggle"
                onClick={() => setShowIssues((v) => !v)}
                aria-expanded={showIssues()}
              >
                {translate(showIssues() ? "Hide {count}" : "Show {count}", {
                  count: count(props.report.missing + props.report.modified, "affected file"),
                })}
              </button>
              <Show when={showIssues()}>
                <ul class="issue-list">
                  <For each={props.report.issues}>
                    {(issue) => (
                      <li class="issue">
                        <span class="issue-kind" data-kind={issue.kind}>
                          {issue.kind === "missing" ? translate("Missing") : issue.kind === "unreadable" ? translate("Unreadable") : translate("Changed")}
                        </span>
                        <span class="issue-path">{issue.path}</span>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </li>
          </Show>
        </ul>
      </Show>
    </div>
  );
}

function VirusRow(props: { game: Game; busy: boolean }) {
  const last = () => props.game.lastScan;
  const report = () => scanReports[props.game.id];
  const title = () => {
    switch (last()?.status) {
      case "clean":
        return translate("No viruses found");
      case "threats":
        return translate("{count} found", { count: count(last()?.threats ?? 0, "threat") });
      case "unavailable":
        return translate("Virus scan unavailable");
      default:
        return translate("Not scanned for viruses");
    }
  };
  const detail = () => {
    const l = last();
    if (!l) return translate("Checks the game's programs and scripts with your antivirus. Takes seconds.");
    if (l.status === "unavailable") return translateBackend(report()?.message ?? "No antivirus could be reached.");
    return `${count(l.filesScanned, "program file")} · ${timeAgo(l.at)}`;
  };

  return (
    <div class="baseline" data-tone={last()?.status}>
      <Switch fallback={<ShieldCheck class="baseline-icon" />}>
        <Match when={last()?.status === "threats"}>
          <ShieldX class="baseline-icon" />
        </Match>
        <Match when={last()?.status === "unavailable"}>
          <ShieldAlert class="baseline-icon" />
        </Match>
      </Switch>
      <div class="baseline-copy">
        <span class="baseline-title">{title()}</span>
        <span class="baseline-detail">{detail()}</span>
        <Show when={last()?.status === "threats" && report()?.threats.length}>
          <ul class="issue-list">
            <For each={report()?.threats}>
              {(threat) => (
                <li class="issue">
                  <span class="issue-kind" data-kind="missing">
                    {translate("Threat")}
                  </span>
                  <span class="issue-path" title={threat.name ?? undefined}>
                    {threat.path}
                    {threat.name ? ` · ${threat.name}` : ""}
                  </span>
                </li>
              )}
            </For>
          </ul>
        </Show>
      </div>
      <Button size="sm" variant="ghost" class="baseline-action" disabled={props.busy} onClick={() => void scan(props.game.id)}>
        {last() ? translate("Scan again") : translate("Scan")}
      </Button>
    </div>
  );
}

function StatsPanel(props: { game: Game }) {
  return (
    <section class="panel stats-strip" aria-labelledby="stats-title">
      <div class="stats-main">
        <h2 id="stats-title" class="panel-eyebrow">
          {translate("Play time")}
        </h2>
        <p class="stat-big">{playtime(props.game.playtimeSecs)}</p>
      </div>
      <dl class="stat-grid">
        <div>
          <dt>{translate("Sessions")}</dt>
          <dd>{props.game.sessions.toLocaleString(language())}</dd>
        </div>
        <div>
          <dt>{translate("Last played")}</dt>
          <dd>{props.game.lastPlayed ? timeAgo(props.game.lastPlayed) : translate("Never")}</dd>
        </div>
        <div>
          <dt>{translate("Added")}</dt>
          <dd>{timeAgo(props.game.addedAt)}</dd>
        </div>
      </dl>
    </section>
  );
}

function LaunchPanel(props: { game: Game }) {
  return (
    <section class="panel" aria-labelledby="launch-title">
      <header class="panel-header-inline">
        <h2 id="launch-title" class="panel-eyebrow">
          {translate("Launch")}
        </h2>
        <Button variant="ghost" size="sm" onClick={() => setDialog({ type: "properties", id: props.game.id, tab: "launch" })}>
          {translate("Edit")}
        </Button>
      </header>
      <dl class="detail-list">
        <div>
          <dt>{translate("Executable")}</dt>
          <dd class="mono" title={props.game.executable}>
            {relativeTo(props.game.installDir, props.game.executable)}
          </dd>
        </div>
        <div>
          <dt>{translate("Options")}</dt>
          <dd class={props.game.launchArgs ? "mono" : "muted"}>{props.game.launchArgs || translate("None")}</dd>
        </div>
        <div>
          <dt>{translate("Folder")}</dt>
          <dd>
            <button type="button" class="link-path" title={props.game.installDir} onClick={() => void api.reveal(props.game.id, "folder")}>
              {props.game.installDir}
            </button>
          </dd>
        </div>
        <Show when={props.game.env.length > 0}>
          <div>
            <dt>{translate("Environment")}</dt>
            <dd class="muted">{count(props.game.env.length, "variable")}</dd>
          </div>
        </Show>
      </dl>
    </section>
  );
}
