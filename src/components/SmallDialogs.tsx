import { createResource, createSignal, For, Show } from "solid-js";
import { api, errorText } from "../lib/api";
import { bytes, count } from "../lib/format";
import { backupSaves, findCrimsonSaves, launch, missingRuntimes, patchGame, removeGame, restoreSaves, savesVersion, scan, scanReports, setDialog, store } from "../lib/store";
import { toast } from "../lib/toast";
import type { BackupReason, Game, Runtime, CrimsonMode } from "../lib/types";
import { installUpdate, updater } from "../lib/updater";
import { Button } from "./ui/Button";
import { SettingRow, Switch } from "./ui/Switch";
import { BackupCopyFolder } from "./BackupCopyFolder";
import { Dialog } from "./ui/Dialog";
import { Progress } from "./ui/Spinner";
import { language, type Message, translate } from "../lib/i18n";

export function RemoveDialog(props: { game: Game }) {
  const [busy, setBusy] = createSignal(false);
  const confirm = async () => {
    setBusy(true);
    await removeGame(props.game.id);
    setBusy(false);
    setDialog(null);
  };
  return (
    <Dialog
      title={translate("Remove {game}?", { game: props.game.name })}
      description={translate("CrimsonRun forgets the game, its artwork, play time and baseline. The game's files and your save backups stay on your drive.")}
      onClose={() => setDialog(null)}
      busy={busy()}
      size="sm"
      footer={
        <>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" onClick={() => setDialog(null)} data-autofocus>
            {translate("Cancel")}
          </Button>
          <Button variant="destructive" loading={busy()} onClick={() => void confirm()}>
            {translate("Remove")}
          </Button>
        </>
      }
    >
      {null}
    </Dialog>
  );
}

export function UpdateDialog() {
  const update = () => updater.available();
  const working = () => updater.status() === "downloading" || updater.status() === "installing";
  return (
    <Dialog
      title={`CrimsonRun ${update()?.version ?? ""}`}
      description={translate("You have {version}. CrimsonRun restarts to finish the update; running games keep running.", {
        version: updater.appVersion(),
      })}
      onClose={() => setDialog(null)}
      busy={working()}
      size="md"
      footer={
        <>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" onClick={() => setDialog(null)} disabled={working()}>
            {translate("Later")}
          </Button>
          <Button variant="primary" loading={working()} onClick={() => void installUpdate()} data-autofocus>
            {working() ? (updater.status() === "installing" ? translate("Installing") : translate("Downloading")) : translate("Install and restart")}
          </Button>
        </>
      }
    >
      <Show when={working()}>
        <Progress value={updater.status() === "installing" ? null : updater.progress()} />
      </Show>
      <Show when={updater.status() === "error"}>
        <p class="callout" data-level="error">
          <span>{updater.error()}</span>
        </p>
      </Show>
      <div class="release-notes">{update()?.body?.trim() || translate("This release has no notes.")}</div>
    </Dialog>
  );
}

const reasonLabels: Record<BackupReason, Message> = {
  beforeLaunch: "Before first launch",
  afterSession: "After playing",
  manual: "Backed up by you",
  beforeRestore: "Before a restore",
};

/** Lists save backups and exposes save settings for the managed Crimson installation. */
export function SavesDialog(props: { game: Game; manage?: boolean }) {
  const [backups] = createResource(
    () => [props.game.id, savesVersion()] as const,
    ([id]) => api.listSaveBackups(id).catch(() => []),
  );
  const [confirming, setConfirming] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);

  const managing = () => !!props.manage;
  const gameBusy = () => !!store.running[props.game.id] || !!store.launching[props.game.id];
  const close = () => setDialog(null);

  async function withBusy(action: () => Promise<unknown>) {
    if (busy()) return;
    setBusy(true);
    try {
      await action();
    } catch (error) {
      toast(translate("Could not save"), { tone: "danger", detail: errorText(error) });
    } finally {
      setBusy(false);
    }
  }

  const [slots] = createResource(
    () => managing() && props.game.saveDir ? [props.game.id, props.game.saveDir, savesVersion(), gameBusy()] as const : null,
    ([id]) => api.crimsonStorySlots(id).catch(() => null),
  );
  const localStatus = () => slots.loading ? translate("Checking story saves…")
    : slots() == null ? translate("Could not read story saves. Check the game folder and reopen this window.")
    : slots() === 0 ? translate("No story saves found yet")
    : translate("{count} story save slots found", { count: slots()! });
  const backupPath = () => [store.dataDir, "saves", props.game.id].join(store.hostOs === "windows" ? "\\" : "/");

  const restore = async (backupId: string) => {
    if (gameBusy()) return;
    await withBusy(async () => {
      if (await restoreSaves(props.game.id, backupId)) {
        setConfirming(null);
        if (!managing()) close();
      }
    });
  };

  return (
    <Dialog
      title={translate(managing() ? "Save settings" : "Restore saves")}
      description={managing() ? translate("Wait for the game to finish saving before you quit. Backups contain only progress already written to disk.") : translate("Puts {game}'s save folder back the way it was. Your current saves are backed up first, so nothing is lost.", {
        game: props.game.name,
      })}
      onClose={close}
      busy={busy()}
      size={managing() ? "lg" : "md"}
    >
      <Show when={managing()}>
        <div class="setting-card crimson-save-options">
          <SettingRow label={translate("Save folder")} description={
            <Show when={props.game.saveDir} fallback={translate("Check the game folder for MicrosoftGame.config.")}>
              {(folder) => <>
                <span class="settings-folder-path" title={folder()}>{folder()}</span>
                <span class="crimson-story-status" role="status">{localStatus()}</span>
              </>}
            </Show>
          }>
            <div class="input-row">
              <Show when={!props.game.saveDir} fallback={
                <Button size="sm" onClick={() => void api.reveal(props.game.id, "saves").catch((error) =>
                  toast(translate("Could not open the folder"), { tone: "warning", detail: errorText(error) }))}>
                  {translate("Open")}
                </Button>
              }>
                <Button size="sm" disabled={busy()} onClick={() => void withBusy(() => findCrimsonSaves(props.game.id))}>
                  {translate("Find automatically")}
                </Button>
              </Show>
            </div>
          </SettingRow>
          <Switch
            label={translate("Back up saves automatically")}
            description={translate("Keep up to 20 local backups. Back up existing saves before first play and changes after each session.")}
            checked={props.game.backupSaves}
            disabled={busy()}
            onChange={(enabled) => void withBusy(() => patchGame(props.game.id, { backupSaves: enabled }))}
          />
          <BackupCopyFolder compact disabled={busy()} />
        </div>
        <div class="crimson-save-history-head">
          <h3>{translate("Save backups")}</h3>
          <Button size="sm" disabled={busy() || gameBusy() || !props.game.saveDir}
            onClick={() => void withBusy(() => backupSaves(props.game.id))}>{translate("Back up now")}</Button>
        </div>
        <p class="crimson-backup-path" title={backupPath()}>{backupPath()}</p>
        <Show when={(backups()?.length ?? 0) > 0}>
          <p class="panel-note">{translate("Restoring replaces progress and game settings. CrimsonRun backs up the current files first.")}</p>
        </Show>
      </Show>
      <Show when={(backups() ?? []).length > 0} fallback={<p class="panel-note">{translate(backups.loading ? "Reading backups…" : "No backups yet.")}</p>}>
        <ul class="backup-list">
          <For each={backups()}>
            {(b) => (
              <li class="backup">
                <div class="backup-copy">
                  <span class="backup-when">{new Date(b.at * 1000).toLocaleString(language())}</span>
                  <span class="backup-detail">
                    {translate(reasonLabels[b.reason])} · {count(b.files, "file")} · {bytes(b.bytes)}
                  </span>
                </div>
                <Show
                  when={confirming() === b.id}
                  fallback={
                    <Button size="sm" onClick={() => setConfirming(b.id)} disabled={busy() || gameBusy()}>
                      {translate("Restore")}
                    </Button>
                  }
                >
                  <Button size="sm" variant="ghost" onClick={() => setConfirming(null)} disabled={busy()}>
                    {translate("Cancel")}
                  </Button>
                  <Button size="sm" variant="primary" loading={busy()} disabled={gameBusy()} onClick={() => void restore(b.id)}>
                    {translate("Restore this backup")}
                  </Button>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </Dialog>
  );
}

/** Asks before starting a game whose last virus scan found threats. */
export function ThreatsDialog(props: { game: Game; crimsonMode?: CrimsonMode }) {
  const report = () => scanReports[props.game.id];
  return (
    <Dialog
      title={translate("Threats were found in this game")}
      description={translate("Your antivirus flagged {count} in {game}. Starting it could harm your computer.", {
        game: props.game.name,
        count: count(props.game.lastScan?.threats ?? 0, "file"),
      })}
      onClose={() => setDialog(null)}
      size="sm"
      footer={
        <>
          <Button variant="ghost" class="btn-danger-ghost" onClick={() => {
            setDialog(null);
            void launch(props.game.id, { threats: true, crimsonMode: props.crimsonMode });
          }}>
            {translate("Play anyway")}
          </Button>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" onClick={() => {
            setDialog(null);
            void scan(props.game.id);
          }}>
            {translate("Scan again")}
          </Button>
          <Button variant="primary" onClick={() => setDialog(null)} data-autofocus>
            {translate("Don't play")}
          </Button>
        </>
      }
    >
      <Show when={report()?.threats.length}>
        <ul class="issue-list">
          <For each={report()?.threats}>
            {(t) => (
              <li class="issue">
                <span class="issue-kind" data-kind="missing">
                  {translate("Threat")}
                </span>
                <span class="issue-path">{t.path}</span>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </Dialog>
  );
}

/** Before Play: runtimes the game needs that this computer is missing. */
export function RuntimesDialog(props: { game: Game; runtimes: Runtime[]; crimsonMode?: CrimsonMode }) {
  const [list, setList] = createSignal(props.runtimes);
  const [checking, setChecking] = createSignal(false);
  const [started, setStarted] = createSignal<Record<string, boolean>>({});

  const install = async (runtime: Runtime) => {
    try {
      await api.installRuntime(props.game.id, runtime.id);
      setStarted({ ...started(), [runtime.id]: true });
    } catch (e) {
      toast(translate("Could not start the installer"), { tone: "danger", detail: errorText(e) });
    }
  };

  const checkAgain = async () => {
    setChecking(true);
    const missing = await missingRuntimes(props.game.id);
    setChecking(false);
    if (missing.length === 0) {
      setDialog(null);
      toast(translate("Everything the game needs is installed"), { tone: "success" });
      void launch(props.game.id, { threats: true, runtimes: true, crimsonMode: props.crimsonMode });
    } else {
      setList(missing);
    }
  };

  return (
    <Dialog
      title={translate("Install what this game needs")}
      description={translate(
        list().length === 1
          ? "{game} uses a runtime this computer does not have yet. Without it, the game will most likely not start."
          : "{game} uses runtimes this computer does not have yet. Without them, the game will most likely not start.",
        { game: props.game.name },
      )}
      onClose={() => setDialog(null)}
      size="md"
      footer={
        <>
          <Button
            variant="ghost"
            onClick={() => {
              setDialog(null);
              void launch(props.game.id, { threats: true, runtimes: true, crimsonMode: props.crimsonMode });
            }}
          >
            {translate("Play anyway")}
          </Button>
          <div class="dialog-footer-spacer" />
          <Button variant="primary" loading={checking()} onClick={() => void checkAgain()} data-autofocus>
            {translate("Check again")}
          </Button>
        </>
      }
    >
      <ul class="backup-list">
        <For each={list()}>
          {(runtime) => (
            <li class="backup">
              <div class="backup-copy">
                <span class="backup-when">{runtime.name}</span>
                <span class="backup-detail">
                  {started()[runtime.id]
                    ? translate("Finish the installer, then choose Check again.")
                    : runtime.installer
                      ? translate("Installer included with the game")
                      : translate("Download from Microsoft")}
                </span>
              </div>
              <Button size="sm" variant={started()[runtime.id] ? "ghost" : "secondary"} onClick={() => void install(runtime)}>
                {runtime.installer ? translate("Install") : translate("Download")}
              </Button>
            </li>
          )}
        </For>
      </ul>
    </Dialog>
  );
}
