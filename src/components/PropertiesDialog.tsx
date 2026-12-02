import { open } from "@tauri-apps/plugin-dialog";
import { Plus, Sparkles, Trash2, X } from "./icons";
import { createResource, createSignal, For, Match, Show, Switch as SolidSwitch } from "solid-js";
import { api, fileUrl } from "../lib/api";
import { count, timeAgo } from "../lib/format";
import { artworkLabels, generatedArt } from "../lib/art";
import { fetchArtwork, patchGame, type PropertiesTab, CRIMSON_HOME, selectedId, setArtwork, setDialog, store } from "../lib/store";
import type { ArtworkKind, EnvVar, Game, LaunchProfile, SaveLocation } from "../lib/types";
import { FadeImage } from "./GameArt";
import { Button, IconButton } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Switch } from "./ui/Switch";
import { type Message, translate } from "../lib/i18n";

type Tab = PropertiesTab;

const artSlots: { kind: ArtworkKind; hint: Message }[] = [
  { kind: "banner", hint: "Wide hero image, 1920×620 or larger" },
  { kind: "cover", hint: "Portrait, 600×900" },
  { kind: "logo", hint: "Transparent PNG, shown over the banner" },
  { kind: "icon", hint: "Square, shown in the sidebar" },
];

export function PropertiesDialog(props: { game: Game; tab?: Tab }) {
  const managed = selectedId() === CRIMSON_HOME;
  const [tab, setTab] = createSignal<Tab>(props.tab ?? "general");
  const [name, setName] = createSignal(props.game.name);
  const [favorite, setFavorite] = createSignal(props.game.favorite);
  const [completed, setCompleted] = createSignal(props.game.completed);
  const [hidden, setHidden] = createSignal(props.game.hidden);
  const [showOnDiscord, setShowOnDiscord] = createSignal(props.game.showOnDiscord);
  const [profiles, setProfiles] = createSignal<LaunchProfile[]>(props.game.profiles.map((p) => ({ ...p, env: [...p.env] })));
  const [executable, setExecutable] = createSignal(props.game.executable);
  const [args, setArgs] = createSignal(props.game.launchArgs);
  const [workingDir, setWorkingDir] = createSignal<string | null>(props.game.workingDir);
  const [env, setEnv] = createSignal<EnvVar[]>(props.game.env.map((v) => ({ ...v })));
  const [saveDir, setSaveDir] = createSignal<string | null>(props.game.saveDir);
  const [backupSaves, setBackupSaves] = createSignal(props.game.backupSaves);
  const gameSaves = store.hostOs === "windows" && /(?:^|[\\/])(?:Crimson|Scarlett(?:-RTX5060)?)\.exe$/i.test(props.game.executable);
  const [suggestions] = createResource(
    () => (!gameSaves && tab() === "saves" ? props.game.id : null),
    (id) => api.suggestSaveLocations(id).catch((): SaveLocation[] => []),
  );
  const [saving, setSaving] = createSignal(false);
  const [fetching, setFetching] = createSignal(false);

  const close = () => setDialog(null);

  const save = async (e: Event) => {
    e.preventDefault();
    setSaving(true);
    const saved = await patchGame(props.game.id, {
      name: name(),
      favorite: favorite(),
      completed: completed(),
      hidden: hidden(),
      showOnDiscord: showOnDiscord(),
      profiles: profiles(),
      executable: executable(),
      launchArgs: args(),
      workingDir: workingDir(),
      env: env().filter((v) => v.key.trim()),
      saveDir: saveDir(),
      backupSaves: backupSaves(),
    });
    setSaving(false);
    if (saved) close();
  };

  const pickExe = async () => {
    const picked = await open({
      title: translate("Choose the game's executable"),
      defaultPath: props.game.installDir,
      filters: store.hostOs === "windows" ? [{ name: translate("Programs"), extensions: ["exe", "bat", "cmd"] }] : undefined,
    });
    if (typeof picked === "string") setExecutable(picked);
  };

  const pickDir = async () => {
    const picked = await open({ directory: true, title: translate("Choose the working folder"), defaultPath: props.game.installDir });
    if (typeof picked === "string") setWorkingDir(picked);
  };

  const pickSaveDir = async () => {
    const picked = await open({ directory: true, title: translate("Choose the folder where the game saves") });
    if (typeof picked === "string") setSaveDir(picked);
  };

  const pickArt = async (kind: ArtworkKind) => {
    const picked = await open({
      title: translate("Choose an image"),
      filters: [{ name: translate("Images"), extensions: ["png", "jpg", "jpeg", "webp", "gif", "avif"] }],
    });
    if (typeof picked === "string") await setArtwork(props.game.id, kind, picked);
  };

  const findArt = async () => {
    setFetching(true);
    await fetchArtwork(props.game.id, true);
    setFetching(false);
  };

  // Artwork changes apply at once, so read them from the store rather than the snapshot.
  const live = () => store.games.find((g) => g.id === props.game.id) ?? props.game;

  return (
    <Dialog
      title={translate("Properties")}
      description={props.game.name}
      onClose={close}
      busy={saving()}
      size="lg"
      footer={
        <>
          <Button variant="ghost" icon={<Trash2 />} class="btn-danger-ghost" onClick={() => setDialog({ type: "remove", id: props.game.id })}>
            {translate("Remove from library")}
          </Button>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" onClick={close}>
            {translate("Cancel")}
          </Button>
          <Button variant="primary" type="submit" form="properties-form" loading={saving()} disabled={!name().trim()}>
            {translate("Save")}
          </Button>
        </>
      }
    >
      <div class="tabs" role="tablist">
        <For each={["general", "launch", "saves", "artwork"] as Tab[]}>
          {(t) => (
            <button
              type="button"
              role="tab"
              class="tab"
              aria-selected={tab() === t}
              data-active={tab() === t || undefined}
              onClick={() => setTab(t)}
            >
              {{ general: translate("General"), launch: translate("Launch"), saves: translate("Saves"), artwork: translate("Artwork") }[t]}
            </button>
          )}
        </For>
      </div>

      <form id="properties-form" class="form" onSubmit={save}>
        <SolidSwitch>
          <Match when={tab() === "general"}>
            <label class="field">
              <span class="field-label">{translate("Name")}</span>
              <input class="input" value={name()} onInput={(e) => setName(e.currentTarget.value)} data-autofocus />
            </label>
            <div class="setting-card">
              <Switch
                label={translate("Favorite")}
                description={translate("Favorites stay at the top of your library.")}
                checked={favorite()}
                onChange={setFavorite}
              />
              <Switch
                label={translate("Finished")}
                description={translate("You have completed the game.")}
                checked={completed()}
                onChange={setCompleted}
              />
              <Switch
                label={translate("Hide from library")}
                description={translate("It appears only when Show hidden games is on, in the sidebar's sort menu.")}
                checked={hidden()}
                onChange={setHidden}
              />
              <Show when={!managed || store.discordBuiltin || !!store.settings.discordAppId.trim()}>
                <Switch
                  label={translate("Show on Discord")}
                  description={translate("Your Discord profile shows this game while you play it.")}
                  checked={showOnDiscord()}
                  disabled={!store.settings.discordPresence}
                  onChange={setShowOnDiscord}
                />
              </Show>
            </div>
          </Match>

          <Match when={tab() === "launch"}>
            <div class="field">
              <span class="field-label">{translate("Executable")}</span>
              <div class="input-row">
                <input class="input mono" value={executable()} onInput={(e) => setExecutable(e.currentTarget.value)} spellcheck={false} />
                <Button onClick={() => void pickExe()}>{translate("Browse…")}</Button>
              </div>
            </div>
            <label class="field">
              <span class="field-label">{translate("Launch options")}</span>
              <input
                class="input mono"
                value={args()}
                placeholder={translate("e.g. -windowed -dx12")}
                spellcheck={false}
                onInput={(e) => setArgs(e.currentTarget.value)}
              />
              <span class="field-description">{translate("Separate options with spaces. Use quotes for a value with spaces.")}</span>
            </label>
            <div class="field">
              <span class="field-label">{translate("Working folder")}</span>
              <div class="input-row">
                <input
                  class="input mono"
                  value={workingDir() ?? ""}
                  placeholder={translate("The executable's folder")}
                  readOnly
                />
                <Button onClick={() => void pickDir()}>{translate("Browse…")}</Button>
                <Show when={workingDir()}>
                  <IconButton label={translate("Use the executable's folder")} variant="secondary" onClick={() => setWorkingDir(null)}>
                    <X />
                  </IconButton>
                </Show>
              </div>
            </div>
            <div class="field">
              <div class="field-label-row">
                <span class="field-label">{translate("Environment variables")}</span>
                <Button variant="ghost" size="sm" icon={<Plus />} onClick={() => setEnv([...env(), { key: "", value: "" }])}>
                  {translate("Add")}
                </Button>
              </div>
              <Show when={env().length > 0} fallback={<span class="field-description">{translate("None. Some games and mods read settings from these.")}</span>}>
                <div class="env-list">
                  <For each={env()}>
                    {(v, i) => (
                      <div class="input-row">
                        <input
                          class="input mono env-key"
                          placeholder={translate("NAME")}
                          value={v.key}
                          spellcheck={false}
                          onInput={(e) => setEnv(env().map((x, j) => (j === i() ? { ...x, key: e.currentTarget.value } : x)))}
                        />
                        <input
                          class="input mono"
                          placeholder={translate("value")}
                          value={v.value}
                          spellcheck={false}
                          onInput={(e) => setEnv(env().map((x, j) => (j === i() ? { ...x, value: e.currentTarget.value } : x)))}
                        />
                        <IconButton label={translate("Remove variable")} variant="secondary" onClick={() => setEnv(env().filter((_, j) => j !== i()))}>
                          <X />
                        </IconButton>
                      </div>
                    )}
                  </For>
                </div>
              </Show>
            </div>
            <div class="field">
              <div class="field-label-row">
                <span class="field-label">{translate("Launch profiles")}</span>
                <Button
                  variant="ghost"
                  size="sm"
                  icon={<Plus />}
                  onClick={() =>
                    setProfiles([
                      ...profiles(),
                      { id: newProfileId(), name: "", launchArgs: "", executable: null, env: [] },
                    ])
                  }
                >
                  {translate("Add profile")}
                </Button>
              </div>
              <Show
                when={profiles().length > 0}
                fallback={
                  <span class="field-description">
                    {translate("Save other ways to start the game, like DX11 and DX12 or with mods, and pick one next to Play.")}
                  </span>
                }
              >
                <div class="profile-list">
                  <For each={profiles()}>
                    {(profile, i) => {
                      const update = (patch: Partial<LaunchProfile>) =>
                        setProfiles(profiles().map((p, j) => (j === i() ? { ...p, ...patch } : p)));
                      return (
                        <div class="profile-card">
                          <div class="input-row">
                            <input
                              class="input profile-name"
                              placeholder={translate("Name, e.g. DX12")}
                              value={profile.name}
                              onInput={(e) => update({ name: e.currentTarget.value })}
                            />
                            <input
                              class="input mono"
                              placeholder={translate("Launch options")}
                              value={profile.launchArgs}
                              spellcheck={false}
                              onInput={(e) => update({ launchArgs: e.currentTarget.value })}
                            />
                            <IconButton
                              label={translate("Remove profile")}
                              variant="secondary"
                              onClick={() => setProfiles(profiles().filter((_, j) => j !== i()))}
                            >
                              <X />
                            </IconButton>
                          </div>
                          <div class="profile-exe">
                            <span class="field-description mono">
                              {profile.executable ?? translate("Uses the game's executable")}
                            </span>
                            <Button
                              variant="ghost"
                              size="sm"
                              onClick={async () => {
                                const picked = await open({
                                  title: translate("Choose the executable for this profile"),
                                  defaultPath: props.game.installDir,
                                  filters:
                                    store.hostOs === "windows" ? [{ name: translate("Programs"), extensions: ["exe", "bat", "cmd"] }] : undefined,
                                });
                                if (typeof picked === "string") update({ executable: picked });
                              }}
                            >
                              {translate("Change…")}
                            </Button>
                            <Show when={profile.executable}>
                              <Button variant="ghost" size="sm" onClick={() => update({ executable: null })}>
                                {translate("Reset")}
                              </Button>
                            </Show>
                          </div>
                        </div>
                      );
                    }}
                  </For>
                </div>
              </Show>
            </div>
          </Match>

          <Match when={tab() === "saves"}>
            <Show when={!gameSaves} fallback={
              <div class="field">
                <span class="field-label">{translate("Save folder")}</span>
                <span class="settings-folder-path">{saveDir() ?? translate("Not set")}</span>
                <span class="field-description">{translate("Wait for the game to finish saving before you quit. Backups contain only progress already written to disk.")}</span>
              </div>
            }>
            <div class="field">
              <span class="field-label">{translate("Save folder")}</span>
              <div class="input-row">
                <input class="input mono" value={saveDir() ?? ""} placeholder={translate("Not set")} readOnly />
                <Button onClick={() => void pickSaveDir()}>{translate("Browse…")}</Button>
                <Show when={saveDir()}>
                  <IconButton label={translate("Forget the save folder")} variant="secondary" onClick={() => setSaveDir(null)}>
                    <X />
                  </IconButton>
                </Show>
              </div>
              <span class="field-description">
                {translate("Where the game writes its save files. CrimsonRun backs this folder up so a crash or a bad save never costs you progress.")}
              </span>
            </div>

            <div class="field">
              <span class="field-label">{translate("Found on this computer")}</span>
              <Show
                when={!suggestions.loading}
                fallback={<span class="field-description">{translate("Looking for save folders…")}</span>}
              >
                <Show
                  when={(suggestions() ?? []).length > 0}
                  fallback={
                    <span class="field-description">
                      {translate("No likely save folders yet. Play once and save, then look again, or browse to the folder yourself.")}
                    </span>
                  }
                >
                  <div class="candidates" role="radiogroup" aria-label={translate("Suggested save folders")}>
                    <For each={suggestions()}>
                      {(location) => (
                        <button
                          type="button"
                          role="radio"
                          class="candidate"
                          aria-checked={saveDir() === location.path}
                          data-active={saveDir() === location.path || undefined}
                          onClick={() => setSaveDir(location.path)}
                        >
                          <span class="candidate-radio" aria-hidden="true" />
                          <span class="candidate-path" title={location.path}>
                            {location.path}
                          </span>
                          <Show when={location.fromDatabase}>
                            <span class="badge" data-tone="info" title={translate("From the Ludusavi save database")}>
                              {translate("Database")}
                            </span>
                          </Show>
                          <span class="candidate-size">
                            {count(location.files, "file")}
                            <Show when={location.modified}>{(at) => <> · {timeAgo(at())}</>}</Show>
                          </span>
                        </button>
                      )}
                    </For>
                  </div>
                </Show>
              </Show>
            </div>

            </Show>
            <div class="setting-card">
              <Switch
                label={translate("Back up saves automatically")}
                description={translate("Before the first launch and after every session. CrimsonRun keeps the latest 20 backups.")}
                checked={backupSaves()}
                onChange={setBackupSaves}
                disabled={!saveDir()}
              />
            </div>
          </Match>

          <Match when={tab() === "artwork"}>
            <div class="art-grid">
              <For each={artSlots}>
                {(slot) => (
                  <div class="art-slot" data-kind={slot.kind}>
                    <div class="art-preview" style={{ background: generatedArt(live().name, 0.8) }}>
                      <FadeImage
                        src={fileUrl(live().artwork[slot.kind])}
                        fallback={
                          <span class="art-empty">
                            {translate("No {artwork}", { artwork: translate(artworkLabels[slot.kind]).toLowerCase() })}
                          </span>
                        }
                      />
                    </div>
                    <div class="art-slot-copy">
                      <span class="art-slot-label">{translate(artworkLabels[slot.kind])}</span>
                      <span class="art-slot-hint">{translate(slot.hint)}</span>
                    </div>
                    <div class="art-slot-actions">
                      <Button size="sm" onClick={() => void pickArt(slot.kind)}>
                        {translate("Choose…")}
                      </Button>
                      <Show when={live().artwork[slot.kind]}>
                        <Button size="sm" variant="ghost" onClick={() => void setArtwork(props.game.id, slot.kind, null)}>
                          {translate("Remove")}
                        </Button>
                      </Show>
                    </div>
                  </div>
                )}
              </For>
            </div>
            <Show when={!managed || !!store.settings.steamgriddbKey}>
              <div class="art-online">
                <div>
                  <span class="art-slot-label">SteamGridDB</span>
                  <span class="art-slot-hint">
                    <Show when={store.settings.steamgriddbKey} fallback={translate("Add an API key in Settings > Integrations to find artwork online.")}>
                      {translate('Replaces all four images with the best match for "{game}".', { game: live().name })}
                    </Show>
                  </span>
                </div>
                <Button icon={<Sparkles />} loading={fetching()} disabled={!store.settings.steamgriddbKey} onClick={() => void findArt()}>
                  {translate("Find artwork")}
                </Button>
              </div>
            </Show>
          </Match>
        </SolidSwitch>
      </form>
    </Dialog>
  );
}

function newProfileId(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, "0")).join("");
}
