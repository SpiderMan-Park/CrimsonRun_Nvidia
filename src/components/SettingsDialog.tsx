import launcherLicense from "../../LICENSE?raw";
import engineLicense from "../../engine/LICENSE?raw";
import engineNotices from "../../engine/THIRD_PARTY_NOTICES.md?raw";
import credits from "../../engine/CREDITS.md?raw";
import nisLicense from "../../engine/crates/victory-gpu/src/sharpen/LICENSE?raw";
import nvidiaLicense from "../../src-tauri/assets/nvidia-streamline-license.txt?raw";
import dlssLicense from "../../src-tauri/assets/nvngx_dlss.license.txt?raw";
import { ArrowUpRight, Blocks, Bug, Eye, EyeOff, FolderOpen, Gamepad2, Info, Palette, RefreshCw, ScrollText, Settings2, X } from "./icons";
import { createSignal, For, type JSX, Match, Show, Switch as SolidSwitch } from "solid-js";
import { open } from "@tauri-apps/plugin-dialog";
import { api, fileUrl } from "../lib/api";
import { timeAgo } from "../lib/format";
import { type Message, translate } from "../lib/i18n";
import { type SettingsSection, saveSettings, CRIMSON_HOME, selectedId, setBackdropImage, setDialog, store } from "../lib/store";
import { ACCENT_ORDER, accentColor } from "../lib/theme";
import type { Accent, Language } from "../lib/types";
import { checkForUpdates, updater } from "../lib/updater";
import { BrandMark } from "./BrandMark";
import { Button, IconButton } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Segmented, SettingRow as Row, Switch } from "./ui/Switch";
import { BackupCopyFolder } from "./BackupCopyFolder";

const sections: { id: SettingsSection; label: Message; icon: () => JSX.Element }[] = [
  { id: "general", label: "General", icon: () => <Settings2 /> },
  { id: "appearance", label: "Appearance", icon: () => <Palette /> },
  { id: "games", label: "Games", icon: () => <Gamepad2 /> },
  { id: "integrations", label: "Integrations", icon: () => <Blocks /> },
  { id: "updates", label: "Updates", icon: () => <RefreshCw /> },
  { id: "about", label: "About", icon: () => <Info /> },
];

export function SettingsDialog(props: { section?: SettingsSection }) {
  const compact = selectedId() === CRIMSON_HOME;
  const requested = props.section ?? "general";
  const [section, setSection] = createSignal<SettingsSection>(
    compact && requested === "updates" ? "about"
      : compact && requested === "integrations" ? "general"
        : requested,
  );
  const navigation = compact
    ? sections.filter((item) => item.id !== "integrations" && item.id !== "updates")
    : sections;
  const s = () => store.settings;

  return (
    <Dialog title={translate("Settings")} onClose={() => setDialog(null)} size="xl" bare class="settings">
      <IconButton label={translate("Close")} size="sm" class="settings-close" onClick={() => setDialog(null)}>
        <X />
      </IconButton>
      <nav class="settings-nav" aria-label={translate("Settings sections")}>
        <h2 class="settings-nav-title">{translate("Settings")}</h2>
        <For each={navigation}>
          {(item) => (
            <button
              type="button"
              class="settings-nav-item"
              data-active={section() === item.id || undefined}
              aria-current={section() === item.id ? "page" : undefined}
              onClick={() => setSection(item.id)}
            >
              {item.icon()}
              <span>{translate(item.label)}</span>
              <Show when={(item.id === "updates" || (compact && item.id === "about")) && updater.available()}>
                <span class="settings-nav-dot" />
              </Show>
            </button>
          )}
        </For>
      </nav>

      <div class="settings-panel">
        <div class="settings-panel-scroll">
          <SolidSwitch>
            <Match when={section() === "general"}>
              <SettingsHeader title={translate("General")} />
              <div class="setting-card">
                <Row label={translate("Language")}>
                  <select
                    class="select-control language-select"
                    aria-label={translate("Language")}
                    value={s().language}
                    onChange={(e) => {
                      const language = e.currentTarget.value as Language;
                      if (language !== s().language) void saveSettings({ language });
                    }}
                  >
                    <option value="en" lang="en">English</option>
                    <option value="zh-CN" lang="zh-CN">简体中文</option>
                  </select>
                </Row>
              </div>
              <Group title={translate("When a game starts")}>
                <Row label={translate("CrimsonRun window")} description={translate("What the launcher does while you play.")}>
                  <Segmented
                    label={translate("CrimsonRun window")}
                    value={s().launchBehavior}
                    onChange={(v) => void saveSettings({ launchBehavior: v })}
                    options={[
                      { value: "keepOpen", label: translate("Stay open") },
                      { value: "minimize", label: translate("Minimize") },
                      { value: "hide", label: translate("Hide") },
                    ]}
                  />
                </Row>
                <Show when={!compact || s().launchBehavior !== "keepOpen"}>
                  <Switch
                    label={translate("Come back when the game closes")}
                    description={translate("Restore the CrimsonRun window after a session ends.")}
                    checked={s().restoreOnExit}
                    disabled={s().launchBehavior === "keepOpen"}
                    onChange={(v) => void saveSettings({ restoreOnExit: v })}
                  />
                </Show>
              </Group>
              <SystemSettings compact={compact} />
              <Show when={compact && (store.discordBuiltin || !!s().discordAppId.trim())}>
                <DiscordSettings compact />
              </Show>
            </Match>

            <Match when={section() === "appearance"}>
              <SettingsHeader title={translate("Appearance")} />
              <AppearanceSettings />
            </Match>

            <Match when={section() === "games"}>
              <SettingsHeader title={translate("Games")} />
              <Show when={compact} fallback={<LibraryGameSettings />}>
                <CrimsonGameSettings />
              </Show>
            </Match>

            <Match when={!compact && section() === "integrations"}>
              <SettingsHeader title={translate("Integrations")} />
              <DiscordSettings />
              <ArtworkSettings />
            </Match>

            <Match when={!compact && section() === "updates"}>
              <SettingsHeader title={translate("Updates")} />
              <UpdateSettings />
            </Match>

            <Match when={section() === "about"}>
              <About compact={compact} />
            </Match>
          </SolidSwitch>
        </div>
      </div>
    </Dialog>
  );
}

/** Backdrop, accent colour and motion. */
function AppearanceSettings() {
  const s = () => store.settings;
  const chooseImage = async () => {
    const picked = await open({
      title: translate("Choose a backdrop image"),
      filters: [{ name: translate("Images"), extensions: ["png", "jpg", "jpeg", "webp", "gif", "avif"] }],
    });
    if (typeof picked === "string") await setBackdropImage(picked);
  };
  const accentNames: Record<Accent, Message> = {
    blue: "Blue",
    violet: "Violet",
    pink: "Pink",
    green: "Green",
    orange: "Orange",
    white: "White",
  };

  return (
    <>
      <Group title={translate("Backdrop")}>
        <Row label={translate("Behind your library")} description={translate("Fills the window behind the library and game pages.")}>
          <Segmented
            label={translate("Backdrop")}
            value={s().backdrop}
            onChange={(v) => {
              if (v === "custom" && !s().backdropImage) void chooseImage();
              else void saveSettings({ backdrop: v });
            }}
            options={[
              { value: "none", label: translate("None") },
              { value: "aurora", label: translate("Aurora") },
              { value: "game", label: translate("Game art") },
              { value: "custom", label: translate("Image") },
            ]}
          />
        </Row>
        <Show when={s().backdrop === "custom"}>
          <Row label={translate("Image")} description={s().backdropImage ? translate("Shown behind CrimsonRun, softly dimmed.") : translate("No image chosen yet.")}>
            <div class="input-row">
              <Show when={fileUrl(s().backdropImage)}>{(src) => <img class="backdrop-thumb" src={src()} alt="" />}</Show>
              <Button onClick={() => void chooseImage()}>{s().backdropImage ? translate("Change…") : translate("Choose…")}</Button>
            </div>
          </Row>
        </Show>
        <Row label={translate("Strength")} description={translate("How strongly the backdrop shows through.")}>
          <input
            class="slider"
            type="range"
            min="15"
            max="100"
            step="5"
            value={s().backdropStrength}
            disabled={s().backdrop === "none"}
            aria-label={translate("Backdrop strength")}
            onChange={(e) => void saveSettings({ backdropStrength: Number(e.currentTarget.value) })}
          />
        </Row>
      </Group>

      <Group title={translate("Accent color")}>
        <Row label={translate("Play and highlights")} description={translate(accentNames[s().accent])}>
          <div class="swatches" role="radiogroup" aria-label={translate("Accent color")}>
            <For each={ACCENT_ORDER}>
              {(accent) => (
                <button
                  type="button"
                  role="radio"
                  class="swatch"
                  style={{ "--swatch": accentColor(accent) }}
                  aria-label={translate(accentNames[accent])}
                  aria-checked={s().accent === accent}
                  data-active={s().accent === accent || undefined}
                  onClick={() => void saveSettings({ accent })}
                />
              )}
            </For>
          </div>
        </Row>
      </Group>

      <Group title={translate("Motion")}>
        <Switch
          label={translate("Launch animation")}
          description={translate("Show the logo when CrimsonRun opens.")}
          checked={s().launchAnimation}
          onChange={(v) => void saveSettings({ launchAnimation: v })}
        />
        <Switch
          label={translate("Reduce motion")}
          description={translate("Turns off transitions and animated effects.")}
          checked={s().reduceMotion}
          onChange={(v) => void saveSettings({ reduceMotion: v })}
        />
      </Group>
    </>
  );
}

function SettingsHeader(props: { title: string }) {
  return <h2 class="settings-title">{props.title}</h2>;
}

function Group(props: { title: string; children: JSX.Element }) {
  return (
    <section class="settings-group">
      <h3 class="settings-group-title">{props.title}</h3>
      <div class="setting-card">{props.children}</div>
    </section>
  );
}

function LibraryGameSettings() {
  const s = () => store.settings;
  return (
    <>
      <Group title={translate("Safety")}>
        <Switch
          label={translate("Scan new games for viruses")}
          description={translate("Your antivirus checks a game's programs and scripts before it is added. Takes seconds.")}
          checked={s().scanNewGames}
          onChange={(v) => void saveSettings({ scanNewGames: v })}
        />
        <Switch
          label={translate("Check files before launching")}
          description={translate("Runs a quick check first and stops if required files are missing.")}
          checked={s().verifyBeforeLaunch}
          onChange={(v) => void saveSettings({ verifyBeforeLaunch: v })}
        />
      </Group>
      <SaveSettings />
      <Group title={translate("Library")}>
        <Row label={translate("Sort games by")} description={translate("Favorites always come first.")}>
          <Segmented
            label={translate("Sort games by")}
            value={s().librarySort}
            onChange={(v) => void saveSettings({ librarySort: v })}
            options={[
              { value: "recent", label: translate("Recent") },
              { value: "name", label: translate("Name") },
              { value: "playtime", label: translate("Play time") },
            ]}
          />
        </Row>
      </Group>
      <Show when={store.hostOs && store.hostOs !== "windows"}>
        <WineSetting />
      </Show>
      <Group title={translate("Storage")}>
        <Row label={translate("Data folder")} description={store.dataDir}>
          <Button icon={<FolderOpen />} onClick={() => void api.openDataDir()}>
            {translate("Open")}
          </Button>
        </Row>
      </Group>
    </>
  );
}

function CrimsonGameSettings() {
  return (
    <div class="setting-card">
      <Switch
        label={translate("Check files before launching")}
        description={translate("Runs a quick check first and stops if required files are missing.")}
        checked={store.settings.verifyBeforeLaunch}
        onChange={(enabled) => void saveSettings({ verifyBeforeLaunch: enabled })}
      />
    </div>
  );
}

function SaveSettings() {
  return (
    <Group title={translate("Saves")}>
      <Switch
        label={translate("Find save folders automatically")}
        description={translate("Uses the free Ludusavi database of save locations for 10,000+ games. CrimsonRun downloads it from GitHub and refreshes it weekly.")}
        checked={store.settings.saveDatabase}
        onChange={(v) => void saveSettings({ saveDatabase: v })}
      />
      <BackupCopyFolder />
    </Group>
  );
}

/** Linux and macOS: where Wine is, for running Windows games. */
function WineSetting() {
  const [path, setPath] = createSignal(store.settings.winePath);
  const dirty = () => path().trim() !== store.settings.winePath;
  return (
    <Group title={translate("Windows games")}>
      <div class="setting-stack">
        <div class="switch-copy">
          <span class="switch-label">Wine</span>
          <span class="switch-description">
            {translate("CrimsonRun runs Windows games through Wine. Leave this empty to use the Wine it finds, or enter the full path to a specific one.")}
          </span>
        </div>
        <div class="input-row">
          <input
            class="input mono"
            placeholder={translate("Find automatically")}
            value={path()}
            spellcheck={false}
            onInput={(e) => setPath(e.currentTarget.value)}
          />
          <Button variant="primary" disabled={!dirty()} onClick={() => void saveSettings({ winePath: path().trim() })}>
            {translate("Save")}
          </Button>
        </div>
      </div>
    </Group>
  );
}

function DiscordSettings(props: { compact?: boolean }) {
  const [appId, setAppId] = createSignal(store.settings.discordAppId);
  return (
    <Group title="Discord">
      <Switch
        label={translate("Show what you're playing")}
        description={translate("Your Discord profile shows the game while you play, when Discord is open. You can turn it off per game in its Properties.")}
        checked={store.settings.discordPresence}
        onChange={(v) => void saveSettings({ discordPresence: v })}
      />
      <Show when={!props.compact}>
        <div class="setting-stack">
          <div class="switch-copy">
            <span class="switch-label">{translate("Application ID")}</span>
            <span class="switch-description">
              <Show
                when={store.discordBuiltin}
                fallback={translate("Discord needs an application ID. Create a free application named CrimsonRun in Discord's developer portal and paste its ID here.")}
              >
                {translate("CrimsonRun uses its own application. Paste another ID only if you want your status to show a different name.")}
              </Show>
            </span>
          </div>
          <div class="input-row">
            <input
              class="input mono"
              placeholder={store.discordBuiltin ? translate("Built in") : "e.g. 1234567890123456789"}
              value={appId()}
              spellcheck={false}
              onInput={(e) => setAppId(e.currentTarget.value.replace(/[^0-9]/g, ""))}
            />
            <Button
              variant="primary"
              disabled={appId().trim() === store.settings.discordAppId}
              onClick={() => void saveSettings({ discordAppId: appId().trim() })}
            >
              {translate("Save")}
            </Button>
          </div>
          <button type="button" class="text-link" onClick={() => void api.openLink("https://discord.com/developers/applications")}>
            {translate("Open the Discord developer portal")} <ArrowUpRight />
          </button>
        </div>
      </Show>
    </Group>
  );
}

function SystemSettings(props: { compact?: boolean }) {
  const startLabel = () =>
    store.hostOs === "macos" ? translate("Open at login") : store.hostOs === "linux" ? translate("Start when you sign in") : translate("Start with Windows");
  return (
    <Group title={translate(props.compact ? "Window and tray" : "Starting CrimsonRun")}>
      <Switch
        label={translate("Keep CrimsonRun in the tray")}
        description={translate("Closing the window leaves CrimsonRun running in the system tray, ready to start a game.")}
        checked={store.settings.closeToTray}
        onChange={(v) => void saveSettings({ closeToTray: v })}
      />
      <Show when={!props.compact || store.settings.startWithSystem}>
        <Switch
          label={startLabel()}
          description={translate("CrimsonRun opens quietly in the tray when you sign in.")}
          checked={store.settings.startWithSystem}
          onChange={(v) => void saveSettings({ startWithSystem: v })}
        />
      </Show>
      <Row label={translate("Shortcut to open CrimsonRun")} description={translate("Works from anywhere, even when CrimsonRun is in the tray.")}>
        <div class="input-row">
          <ShortcutRecorder value={store.settings.globalShortcut} onChange={(v) => void saveSettings({ globalShortcut: v })} />
          <Show when={props.compact && store.settings.globalShortcut}>
            <Button size="sm" variant="ghost" onClick={() => void saveSettings({ globalShortcut: "" })}>{translate("Clear shortcut")}</Button>
          </Show>
        </div>
      </Row>
    </Group>
  );
}

/** Records a key combination: click, then press the keys. Backspace turns it off. */
function ShortcutRecorder(props: { value: string; onChange: (value: string) => void }) {
  const [recording, setRecording] = createSignal(false);
  const keyName = (e: KeyboardEvent): string | null => {
    if (/^Key[A-Z]$/.test(e.code)) return e.code.slice(3);
    if (/^Digit[0-9]$/.test(e.code)) return e.code.slice(5);
    if (/^F([1-9]|1[0-2])$/.test(e.code)) return e.code;
    if (e.code === "Space") return "Space";
    return null;
  };
  const onKey = (e: KeyboardEvent) => {
    if (!recording()) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") return setRecording(false);
    if (e.key === "Backspace" || e.key === "Delete") {
      setRecording(false);
      return props.onChange("");
    }
    const key = keyName(e);
    const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"].filter(Boolean);
    if (!key || mods.length === 0) return;
    setRecording(false);
    props.onChange([...mods, key].join("+"));
  };
  return (
    <button
      type="button"
      class="shortcut-recorder"
      data-recording={recording() || undefined}
      onClick={() => setRecording((v) => !v)}
      onKeyDown={onKey}
      onBlur={() => setRecording(false)}
      aria-label={
        recording()
          ? translate("Press the new key combination")
          : translate("Shortcut: {shortcut}. Click to change.", { shortcut: props.value || translate("off") })
      }
    >
      <Show when={!recording()} fallback={<span class="shortcut-hint">{translate("Press keys…")}</span>}>
        <Show when={props.value} fallback={<span class="shortcut-hint">{translate("Off")}</span>}>
          <For each={props.value.split("+")}>{(part) => <kbd>{part}</kbd>}</For>
        </Show>
      </Show>
    </button>
  );
}

function ArtworkSettings() {
  const [key, setKey] = createSignal(store.settings.steamgriddbKey);
  const [reveal, setReveal] = createSignal(false);
  const dirty = () => key().trim() !== store.settings.steamgriddbKey;

  return (
    <>
      <IgdbSettings />
      <Group title={translate("Artwork · SteamGridDB")}>
        <div class="setting-stack">
          <div class="switch-copy">
            <span class="switch-label">{translate("API key")}</span>
            <span class="switch-description">
              {translate("CrimsonRun sends a game's name to SteamGridDB only when it looks for that game's artwork. The key stays in your data folder.")}
            </span>
          </div>
          <div class="input-row">
            <input
              class="input mono"
              type={reveal() ? "text" : "password"}
              placeholder={translate("Paste your key")}
              value={key()}
              spellcheck={false}
              autocomplete="off"
              onInput={(e) => setKey(e.currentTarget.value)}
            />
            <Button variant="secondary" onClick={() => setReveal((v) => !v)} icon={reveal() ? <EyeOff /> : <Eye />} aria-label={reveal() ? translate("Hide key") : translate("Show key")} />
            <Button variant="primary" disabled={!dirty()} onClick={() => void saveSettings({ steamgriddbKey: key().trim() })}>
              {translate("Save")}
            </Button>
          </div>
          <button type="button" class="text-link" onClick={() => void api.openLink("https://www.steamgriddb.com/profile/preferences/api")}>
            {translate("Get a free key at steamgriddb.com")} <ArrowUpRight />
          </button>
        </div>
        <Switch
          label={translate("Find artwork for new games")}
          description={translate("Fills in banner, cover, logo and icon when you add a game.")}
          checked={store.settings.autoArtwork}
          disabled={!store.settings.steamgriddbKey}
          onChange={(v) => void saveSettings({ autoArtwork: v })}
        />
      </Group>
    </>
  );
}

function UpdateSettings(props: { embedded?: boolean }) {
  const status = () => updater.status();
  const line = () => {
    if (!store.updatesConfigured) return translate("Automatic updates are not configured.");
    switch (status()) {
      case "checking":
        return translate("Checking for updates…");
      case "upToDate":
        return translate("CrimsonRun is up to date.");
      case "available":
        return translate("CrimsonRun {version} is available.", { version: updater.available()?.version ?? "" });
      case "downloading":
        return translate("Downloading… {percent}%", { percent: Math.round(updater.progress() * 100) });
      case "installing":
        return translate("Installing…");
      case "error":
        return updater.error() || translate("Could not check for updates.");
      default:
        return updater.lastChecked()
          ? translate("Last checked {time}.", { time: timeAgo(updater.lastChecked()! / 1000) })
          : translate("Not checked yet.");
    }
  };

  return (
    <>
      <div class="update-hero">
        <div class="update-hero-copy">
          <Show when={!props.embedded}>
            <span class="update-version">CrimsonRun {updater.appVersion()}</span>
          </Show>
          <span class="update-status" data-status={status()}>
            {line()}
          </span>
        </div>
        <Show when={store.updatesConfigured}>
          <Show
            when={status() === "available"}
            fallback={
              <Button icon={<RefreshCw />} loading={status() === "checking"} onClick={() => void checkForUpdates(true)}>
                {translate("Check now")}
              </Button>
            }
          >
            <Button variant="primary" onClick={() => setDialog({ type: "update" })}>
              {translate("View update")}
            </Button>
          </Show>
        </Show>
      </div>
      <Show when={store.updatesConfigured}>
        <Group title={translate("Automatic updates")}>
          <Switch
            label={translate("Check for updates when CrimsonRun starts")}
            description={translate("Checks the configured source for new releases. Updates are signed and install only when you choose.")}
            checked={store.settings.checkForUpdates}
            onChange={(v) => void saveSettings({ checkForUpdates: v })}
          />
        </Group>
      </Show>
      <Show when={!props.embedded}>
        <Group title={translate("Release notes")}>
          <Row label={translate("Changelog")} description={translate("Everything that changed in each version.")}>
            <Button icon={<ScrollText />} onClick={() => setDialog({ type: "changelog" })}>
              {translate("Open")}
            </Button>
          </Row>
        </Group>
      </Show>
    </>
  );
}

const osNames: Record<string, string> = { windows: "Windows", macos: "macOS", linux: "Linux" };
const archNames: Record<string, string> = { x86_64: "x64", aarch64: "ARM64", x86: "x86" };

function About(props: { compact?: boolean }) {
  const platform = () =>
    [osNames[store.hostOs] ?? store.hostOs, archNames[store.hostArch] ?? store.hostArch].filter(Boolean).join(" · ");

  return (
    <div class="about">
      <header class="about-header">
        <h2>
          <BrandMark class="about-mark" />
        </h2>
        <Show when={!props.compact}>
          <p class="about-tagline">{translate("A clean, fast launcher for the games on your drive.")}</p>
        </Show>
      </header>

      <dl class="about-details setting-card">
        <div class="about-row">
          <dt>{translate("Version")}</dt>
          <dd>{updater.appVersion()}</dd>
        </div>
        <div class="about-row">
          <dt>{translate("Platform")}</dt>
          <dd>{platform()}</dd>
        </div>
        <div class="about-row">
          <dt>{translate("License")}</dt>
          <dd>{store.embeddedEngine ? translate("Client · MIT / Engine · GPL-3.0-or-later") : "MIT"}</dd>
        </div>
        <Show when={store.embeddedEngine}>
          <div class="about-row">
            <dt>{translate("Included")}</dt>
            <dd>{translate("Engine, keyboard and mouse, presets, shader compiler")}</dd>
          </div>
          <div class="about-row">
            <dt>{translate("NVIDIA frame generation")}</dt>
            <dd>{translate(store.embeddedNvidia ? "Streamline 2.14.16 and VC++ x64 · bundled" : "Not bundled")}</dd>
          </div>
          <div class="about-row">
            <dt>WebView2</dt>
            <dd>{translate(store.embeddedWebview ? "Offline fallback included" : "Not bundled")}</dd>
          </div>
          <div class="about-row">
            <dt>{translate("Player provides")}</dt>
            <dd>{translate("GTA VI 1.0.2.1 game folder only")}</dd>
          </div>
          <div class="about-row">
            <dt>{translate("Created on this PC")}</dt>
            <dd>{translate("Saves, backups and shader and pipeline caches")}</dd>
          </div>
        </Show>
      </dl>
      <details class="crimson-licenses">
        <summary>{translate("View licenses and credits")}</summary>
        <pre tabindex="0">{[launcherLicense, ...(store.embeddedEngine ? [engineLicense, engineNotices, nisLicense, credits] : []),
          ...(store.embeddedNvidia ? [nvidiaLicense, dlssLicense] : [])].join("\n\n")}</pre>
      </details>
      <Show when={props.compact}>
        <div class="about-actions">
          <Button icon={<ScrollText />} onClick={() => setDialog({ type: "changelog" })}>{translate("Changelog")}</Button>
          <Button icon={<FolderOpen />} onClick={() => void api.openDataDir()}>{translate("Open data folder")}</Button>
        </div>
        <Show when={store.updatesConfigured}><UpdateSettings embedded /></Show>
      </Show>

      <Show when={store.repository}>
        {(repository) => (
          <div class="about-actions">
            <Button icon={<ArrowUpRight />} onClick={() => void api.openLink(repository())}>
              {translate("Source code")}
            </Button>
            <Button icon={<Bug />} onClick={() => void api.openLink(`${repository()}/issues/new/choose`)}>
              {translate("Report an issue")}
            </Button>
          </div>
        )}
      </Show>
    </div>
  );
}

/** Twitch developer credentials, for game details from IGDB. */
function IgdbSettings() {
  const [id, setId] = createSignal(store.settings.igdbClientId);
  const [secret, setSecret] = createSignal(store.settings.igdbClientSecret);
  const [reveal, setReveal] = createSignal(false);
  const dirty = () => id().trim() !== store.settings.igdbClientId || secret().trim() !== store.settings.igdbClientSecret;
  return (
    <Group title={translate("Game details · IGDB")}>
      <div class="setting-stack">
        <div class="switch-copy">
          <span class="switch-label">{translate("Client ID and secret")}</span>
          <span class="switch-description">
            {translate("Adds a description, genres, release date, developer and time to beat to each game. IGDB is free with a Twitch developer application. CrimsonRun sends a game's name to IGDB only when it looks up that game.")}
          </span>
        </div>
        <input
          class="input mono"
          placeholder={translate("Client ID")}
          value={id()}
          spellcheck={false}
          autocomplete="off"
          onInput={(e) => setId(e.currentTarget.value)}
        />
        <div class="input-row">
          <input
            class="input mono"
            type={reveal() ? "text" : "password"}
            placeholder={translate("Client secret")}
            value={secret()}
            spellcheck={false}
            autocomplete="off"
            onInput={(e) => setSecret(e.currentTarget.value)}
          />
          <Button variant="secondary" onClick={() => setReveal((v) => !v)} icon={reveal() ? <EyeOff /> : <Eye />} aria-label={reveal() ? translate("Hide secret") : translate("Show secret")} />
          <Button
            variant="primary"
            disabled={!dirty()}
            onClick={() => void saveSettings({ igdbClientId: id().trim(), igdbClientSecret: secret().trim() })}
          >
            {translate("Save")}
          </Button>
        </div>
        <button type="button" class="text-link" onClick={() => void api.openLink("https://dev.twitch.tv/console/apps")}>
          {translate("Create a Twitch application")} <ArrowUpRight />
        </button>
      </div>
    </Group>
  );
}
