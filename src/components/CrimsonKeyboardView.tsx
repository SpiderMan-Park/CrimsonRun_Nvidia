import keyboard from "../assets/keyboard.svg";
import { createEffect, createMemo, createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { api, errorText } from "../lib/api";
import { language, translate } from "../lib/i18n";
import type { Game, CrimsonControlEdit, CrimsonKey } from "../lib/types";
import { openCrimsonPage } from "../lib/store";
import { Plus, RefreshCw, Search, TriangleAlert, X } from "./icons";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";

type Capture = { input: string; index: number };

const keyCodes: Record<string, string> = {
  ArrowUp: "Up", ArrowDown: "Down", ArrowLeft: "Left", ArrowRight: "Right",
  Escape: "Esc", PageUp: "PgUp", PageDown: "PgDn", Space: "Space",
  BracketLeft: "LeftBracket", BracketRight: "RightBracket",
  ShiftLeft: "Shift", ShiftRight: "Shift", ControlLeft: "Ctrl", ControlRight: "Ctrl", AltLeft: "Alt", AltRight: "Alt",
};

function keyboardKey(event: KeyboardEvent) {
  const { code, key } = event;
  if (code.startsWith("Numpad")) return code.replace("Numpad", "Num");
  if (Object.hasOwn(keyCodes, code)) return keyCodes[code]!;
  if (/^[a-z]$/i.test(key)) return key.toUpperCase();
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  return code;
}

function actionLabel(row: CrimsonKey) {
  return language() === "zh-CN" ? row.chinese : row.label;
}

const displayedKeys: Record<string, string> = { LeftBracket: "[", RightBracket: "]", Comma: ",", Up: "↑", Down: "↓", Left: "←", Right: "→" };
const displayKey = (key: string) => key === "Mouse1" ? translate("Left mouse")
  : key === "Mouse2" ? translate("Right mouse")
  : key === "Mouse3" ? translate("Middle mouse")
  : displayedKeys[key] ?? key;

export function CrimsonKeyboardView(props: { game: Game | null }) {
  const [query, setQuery] = createSignal("");
  const [capture, setCapture] = createSignal<Capture>();
  const [saving, setSaving] = createSignal(false);
  const [notice, setNotice] = createSignal("");
  const [error, setError] = createSignal("");
  const [map, { mutate, refetch }] = createResource(() => props.game?.id ?? "", async (id) => {
    try { return { id, map: await api.crimsonControls(id || null), error: "" }; }
    catch (error) { return { id, map: null, error: errorText(error) }; }
  });
  const current = () => map.latest?.id === (props.game?.id ?? "") ? map.latest : undefined;
  const editable = () => Boolean(current()?.map?.configPath);
  const visible = createMemo(() => {
    const words = query().toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
    return (current()?.map?.actions ?? []).filter((row) => {
      const text = [row.controller, row.label, row.chinese, ...row.keys, ...row.keys.map(displayKey)].join(" ").toLocaleLowerCase();
      return words.every((word) => text.includes(word));
    });
  });

  createEffect(() => {
    props.game?.id;
    setCapture(undefined);
    setNotice("");
    setError("");
  });

  const cancel = () => {
    setCapture(undefined);
    setError("");
  };

  async function save(edit: CrimsonControlEdit) {
    const id = props.game?.id;
    if (!id || !editable() || saving()) return;
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const updated = await api.saveCrimsonControls(id, edit);
      if (props.game?.id === id) {
        mutate({ id, map: updated, error: "" });
        setCapture(undefined);
        setNotice(translate(edit.kind === "reset" ? "Default bindings restored." : "Binding saved. Applies when you next start the game."));
      }
    } catch (failure) {
      if (props.game?.id === id) setError(errorText(failure));
    } finally { setSaving(false); }
  }

  function assign(key: string) {
    const editing = capture();
    const data = current()?.map;
    if (!editing || !data || saving()) return;
    if (!data.supportedKeys.includes(key)) {
      setError(translate("This key has no supported in-game keycap."));
      return;
    }
    const owner = data.actions.find((row) => row.keys.includes(key));
    if (owner) {
      if (owner.id === editing.input && owner.keys[editing.index] === key) {
        cancel();
      } else {
        setError(translate("{key} is already bound to {input}.", { key: displayKey(key), input: actionLabel(owner) }));
      }
      return;
    }
    void save({ kind: "assign", ...editing, key });
  }

  onMount(() => {
    const intercept = (event: KeyboardEvent) => {
      if (!capture()) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (event.code === "F2") {
        cancel();
        return;
      }
      if (!event.repeat && !event.isComposing) assign(keyboardKey(event));
    };
    window.addEventListener("keydown", intercept, true);
    window.addEventListener("blur", cancel);
    onCleanup(() => {
      window.removeEventListener("keydown", intercept, true);
      window.removeEventListener("blur", cancel);
    });
  });

  function select(input: string, index: number) {
    setError("");
    setNotice("");
    setCapture({ input, index });
    queueMicrotask(() => document.querySelector<HTMLButtonElement>("[data-crimson-capture]")?.focus());
  }

  function slot(row: CrimsonKey, index: number, value?: string) {
    const active = () => capture()?.input === row.id && capture()?.index === index;
    const text = value ? displayKey(value) : translate("Add alternate key");
    return (
      <Show when={active()} fallback={
        <button type="button" class="crimson-key-button" classList={{ "crimson-key-add": value === undefined }}
          disabled={!editable() || saving()}
          title={translate(value ? "Change key for {input}" : "Add alternate key", { input: actionLabel(row) })}
          aria-label={`${actionLabel(row)} · ${text}`}
          onClick={() => select(row.id, index)}>
          {value ? <kbd>{text}</kbd> : <Plus size={13} />}
        </button>
      }>
        <button type="button" class="crimson-key-button is-capturing" data-crimson-capture aria-describedby="crimson-key-instruction"
          aria-label={translate("Press a key for {input}", { input: actionLabel(row) })}
          onPointerDown={(event) => {
            event.preventDefault();
            if (event.pointerType === "mouse") {
              const key = ["Mouse1", "Mouse3", "Mouse2", "Mouse4", "Mouse5"][event.button];
              if (key) assign(key);
            }
          }}
          onContextMenu={(event) => event.preventDefault()}>
          {translate("Press a key…")}
        </button>
      </Show>
    );
  }

  return (
    <div class="crimson-tool page-enter">
      <header class="crimson-tool-heading">
        <h1>{translate("Key bindings")}</h1>
        <Button size="sm" icon={<RefreshCw />} disabled={!editable() || saving()} onClick={() => {
          cancel();
          void save({ kind: "reset" });
        }}>{translate("Restore default bindings")}</Button>
      </header>
      <Show when={current()?.error}>
        <p class="crimson-alert" role="alert"><TriangleAlert />{current()?.error}
          <Button size="sm" onClick={() => void refetch()}>{translate("Refresh")}</Button>
        </p>
      </Show>
      <Show when={map.loading && !current()}><p class="crimson-tool-empty"><Spinner size={16} />{translate("Reading keyboard bindings…")}</p></Show>
      <Show when={current()?.map}>
        {(data) => (
          <section class="panel crimson-keyboard">
            <Show when={data().unavailable}>
              <p class="crimson-alert" role="status"><TriangleAlert />
                {translate(data().unavailable === "chooseFolder" ? "Choose a Crimson game folder to edit bindings." : "This installation needs the bundled Crimson engine and a supported game build to edit bindings.")}
                <Show when={data().unavailable === "chooseFolder"}>
                  <Button size="sm" onClick={() => openCrimsonPage("play")}>{translate("Go to launch page")}</Button>
                </Show>
              </p>
            </Show>
            <div class="crimson-input-intro">
              <img src={keyboard} alt="" />
              <div><strong>{translate("Keyboard and mouse only")}</strong>
                <p>{translate("Mouse movement controls the camera. Each key maps to one game input. Names follow the Default layout. Use 1 / 2 for vertical steering.")}</p>
              </div>
            </div>
            <div class="crimson-key-controls">
              <label class="crimson-key-search">
                <Search />
                <input type="search" data-crimson-key-search aria-label={translate("Search actions and keys")} placeholder={translate("Search actions and keys")} value={query()} onInput={(event) => { cancel(); setQuery(event.currentTarget.value); }} />
              </label>
            </div>
            <div class="crimson-key-feedback">
              <p class="crimson-key-source" id="crimson-key-instruction" aria-live="polite">
                {capture() ? translate("Press a keyboard key, or click the highlighted keycap with a mouse button.")
                  : notice() || translate("Click a keycap to change it. Changes apply the next time the game starts.")}
              </p>
              <Show when={capture()}>
                <Button size="sm" disabled={saving()} aria-keyshortcuts="F2" onClick={cancel}>{translate("Cancel (F2)")}</Button>
              </Show>
            </div>
            <Show when={error()}><p class="crimson-alert" role="alert"><TriangleAlert />{error()}</p></Show>
            <Show when={data().warning}>
              <p class="crimson-alert" role="status"><TriangleAlert />{translate("The bindings file is invalid. Crimson will use its defaults.")} {data().warning}</p>
            </Show>
            <ul class="crimson-key-list">
              <For each={visible()} fallback={<li class="crimson-key-empty">{translate("No matching actions")}</li>}>
                {(row) => (
                  <li class="crimson-key-row" data-input={row.id}>
                    <div class="crimson-key-action">
                      <strong>{actionLabel(row)}</strong>
                    </div>
                    <div class="crimson-keycaps">
                      {slot(row, 0, row.keys[0])}
                      <Show when={editable() || row.keys.length === 2}>{slot(row, 1, row.keys[1])}</Show>
                      <Show when={editable() && row.keys.length === 2 && capture()?.input !== row.id}>
                        <button type="button" class="crimson-key-button crimson-key-remove"
                          disabled={saving()} title={translate("Remove alternate key")} aria-label={translate("Remove alternate key")}
                          onClick={() => void save({ kind: "removeAlternate", input: row.id })}><X size={13} /></button>
                      </Show>
                    </div>
                  </li>
                )}
              </For>
            </ul>
          </section>
        )}
      </Show>
    </div>
  );
}
