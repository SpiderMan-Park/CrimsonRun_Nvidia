import { createMemo, createResource, createSignal, For, Show } from "solid-js";
import { api, errorText } from "../lib/api";
import { language, translate, type Message } from "../lib/i18n";
import type { Game, CrimsonKey, CrimsonKeymap } from "../lib/types";
import { openCrimsonPage } from "../lib/store";
import { RefreshCw, Search, TriangleAlert } from "./icons";
import { Button } from "./ui/Button";
import { Spinner } from "./ui/Spinner";

const contexts = [
  { id: "all", label: "All contexts", mask: 255 },
  { id: "walk", label: "On foot", mask: 1 },
  { id: "aim", label: "Aiming", mask: 1, actions: "Aim Attack Melee PrecisionAim Shoulder QuickSwap Grenade ZoomIn ZoomOut CoverRadio Crouch Forward Backward Left Right" },
  { id: "melee", label: "Melee", mask: 1, actions: "Aim Attack Melee Jump Forward Backward Left Right MouseLook" },
  { id: "drive", label: "Land and boats", mask: 2 },
  { id: "flight", label: "Aircraft", mask: 4 },
  { id: "bike", label: "Bicycle", mask: 8 },
  { id: "swim", label: "Swimming", mask: 16 },
  { id: "chute", label: "Parachute", mask: 32 },
  { id: "passenger", label: "Passenger", mask: 64 },
  { id: "menu", label: "Menus", mask: 128 },
] satisfies { id: string; label: Message; mask: number; actions?: string }[];

const special: Record<string, Message> = {
  Mouse1: "Left mouse button", Mouse2: "Right mouse button", Mouse3: "Middle mouse button",
  MouseMove: "Move mouse", Up: "Up arrow", Down: "Down arrow", Left: "Left arrow", Right: "Right arrow",
  Comma: "Comma key", LeftBracket: "Left bracket", RightBracket: "Right bracket",
};

const aliases: Record<string, string> = {
  Interact: "开门 拾取 对话 互动 door talk pick up interact",
  EnterVehicle: "上船 下船 上车 下车 进车 进入 车辆 载具 开伞 上下载具 board enter exit boat car",
  Throttle: "油门 前进 加速 开船 增油门 蹬车 throttle accelerate boat", Brake: "刹车 倒车 刹船 后退 减油门 brake reverse",
  Jump: "跳跃 攀爬 闪避 jump climb dodge", Grenade: "快投 引爆 快速投掷 detonate quick throw",
  MouseCapture: "F2 锁鼠标 捕获鼠标 释放鼠标 capture", Pause: "ESC 暂停 继续 pause",
};

const gestures: Record<string, Message> = {
  WeaponWheel: "Tap to holster · Hold for the weapon wheel",
  CoverRadio: "On foot, tap for cover · Hold for the radio or vehicle menu",
  Crouch: "Tap to crouch · Hold to rest when available",
  Radar: "Tap for objectives or radar · Hold for quick navigation",
  Phone: "Tap for phone · Hold for the active scan or in-vehicle action",
  Interact: "Follow the on-screen tap or hold instruction for the current interaction.",
  Map: "Follows the game's view-button setting.",
  Camera: "Follows the game's view-button setting.",
};

const unavailable: Record<NonNullable<CrimsonKeymap["unavailable"]>, Message> = {
  chooseFolder: "Choose a Crimson game folder to see the controls.",
  compatibility: "This installation is using the compatibility keyboard layout.",
};

const sources: Record<NonNullable<CrimsonKeymap["source"]>, Message> = {
  config: "Installed build · bindings.ini",
  defaults: "Installed build · default bindings",
  reference: "Bundled defaults · reference",
};

function actionLabel(row: CrimsonKey) {
  if (language() === "zh-CN") return row.label;
  return row.id.replace(/([a-z])([A-Z])/g, "$1 $2");
}

function keyLabel(key: string) {
  const label = Object.hasOwn(special, key) ? special[key] : undefined;
  return label ? translate(label) : key;
}

export function CrimsonKeyboardView(props: { game: Game | null }) {
  const [query, setQuery] = createSignal("");
  const [context, setContext] = createSignal("all");
  const [map, { refetch }] = createResource(() => props.game?.id ?? "", async (id) => {
    try { return { id, map: await api.crimsonControls(id || null), error: "" }; }
    catch (error) { return { id, map: null, error: errorText(error) }; }
  });
  const current = () => map.latest?.id === (props.game?.id ?? "") ? map.latest : undefined;
  const visible = createMemo(() => {
    const page = contexts.find((item) => item.id === context()) ?? contexts[0]!;
    const words = query().toLocaleLowerCase().trim().split(/\s+/).filter(Boolean);
    return (current()?.map?.actions ?? []).filter((row) => {
      if (!(row.scope & page.mask) || (page.actions && !page.actions.split(" ").includes(row.id))) return false;
      const text = [row.label, actionLabel(row), row.id, aliases[row.id] ?? "", ...row.keys, ...row.keys.map(keyLabel)]
        .join(" ").toLocaleLowerCase();
      return words.every((word) => text.includes(word));
    });
  });

  return (
    <div class="crimson-tool page-enter">
      <header class="crimson-tool-heading">
        <h1>{translate("Controls reference")}</h1>
        <Button size="sm" loading={map.loading} icon={<RefreshCw />} onClick={() => void refetch()}>{translate("Refresh")}</Button>
      </header>
      <Show when={current()?.error}><p class="crimson-alert" role="alert"><TriangleAlert />{current()?.error}</p></Show>
      <Show when={map.loading && !current()}><p class="crimson-tool-empty"><Spinner size={16} />{translate("Reading keyboard bindings…")}</p></Show>
      <Show when={current()?.map}>
        {(data) => (
          <Show when={!data().unavailable} fallback={
            <section class="panel crimson-tool-empty">
              <p>{translate(unavailable[data().unavailable!])}</p>
              <Show when={data().unavailable === "chooseFolder"}>
                <Button size="sm" onClick={() => openCrimsonPage("play")}>{translate("Go to launch page")}</Button>
              </Show>
            </section>
          }>
            <section class="panel crimson-keyboard">
              <Show when={data().source === "reference"}>
                <p class="crimson-alert" role="status"><TriangleAlert />{translate("This game and Crimson executable pair is pending verification. The table shows CrimsonRun defaults.")}</p>
              </Show>
              <div class="crimson-key-controls">
                <label class="crimson-key-search">
                  <Search />
                  <input type="search" data-crimson-key-search aria-label={translate("Search actions and keys")} placeholder={translate("Search actions and keys")} value={query()} onInput={(event) => setQuery(event.currentTarget.value)} />
                </label>
                <select class="select-control" aria-label={translate("Control context")} value={context()} onChange={(event) => setContext(event.currentTarget.value)}>
                  <For each={contexts}>{(item) => <option value={item.id}>{translate(item.label)}</option>}</For>
                </select>
              </div>
              <p class="crimson-key-source" title={data().configPath ?? undefined}>
                {translate(sources[data().source ?? "defaults"])}
                {" · "}{translate("{count} actions", { count: visible().length })}
              </p>
              <Show when={data().warning}>
                <p class="crimson-alert" role="status"><TriangleAlert />{translate("The bindings file is invalid. Crimson will use its defaults.")} {data().warning}</p>
              </Show>
              <ul class="crimson-key-list">
                <For each={visible()} fallback={<li class="crimson-key-empty">{translate("No matching actions")}</li>}>
                  {(row) => (
                    <li class="crimson-key-row" data-action={row.id}>
                      <div>
                        <strong>{actionLabel(row)}</strong>
                        <Show when={gestures[row.id]}>{(hint) => <span class="crimson-key-hint">{translate(hint())}</span>}</Show>
                      </div>
                      <span class="crimson-keycaps">
                        <For each={row.keys}>{(key) => <kbd>{keyLabel(key)}</kbd>}</For>
                      </span>
                    </li>
                  )}
                </For>
              </ul>
            </section>
          </Show>
        )}
      </Show>
    </div>
  );
}
