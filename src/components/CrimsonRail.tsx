import Keyboard from "lucide-solid/icons/keyboard";
import PanelLeftClose from "lucide-solid/icons/panel-left-close";
import PanelLeftOpen from "lucide-solid/icons/panel-left-open";
import { createSignal, For, type JSX, Show } from "solid-js";
import { Play, ScrollText, Settings } from "./icons";
import { translate, type Message } from "../lib/i18n";
import { openCrimsonPage, crimsonPage, setDialog, type CrimsonPage } from "../lib/store";

const KEY = "crimsonrun.rail-folded";
function savedFold() {
  try { return localStorage.getItem(KEY) !== "0"; } catch { return true; }
}
export const [railFolded, setRailFolded] = createSignal(savedFold());

const pages: { id: CrimsonPage; label: Message; icon: () => JSX.Element }[] = [
  { id: "play", label: "Play", icon: () => <Play /> },
  { id: "diagnostics", label: "Logs", icon: () => <ScrollText /> },
  { id: "keyboard", label: "Controls reference", icon: () => <Keyboard /> },
];

export function CrimsonRail() {
  const toggle = () => {
    const folded = !railFolded();
    setRailFolded(folded);
    try { localStorage.setItem(KEY, folded ? "1" : "0"); } catch { /* The preference is optional. */ }
  };
  return (
    <nav class="crimson-rail" aria-label={translate("Crimson navigation")}>
      <div class="crimson-rail-main">
        <For each={pages}>
          {(page) => (
            <button
              type="button"
              class="crimson-rail-item"
              aria-label={translate(page.label)}
              title={translate(page.label)}
              aria-current={crimsonPage() === page.id ? "page" : undefined}
              data-crimson-page={page.id}
              onClick={() => openCrimsonPage(page.id)}
            >
              {page.icon()}
              <span>{translate(page.label)}</span>
            </button>
          )}
        </For>
      </div>
      <div class="crimson-rail-footer">
        <button class="crimson-rail-item" type="button" title={translate("Settings")} aria-label={translate("Settings")} onClick={() => setDialog({ type: "settings" })}>
          <Settings /><span>{translate("Settings")}</span>
        </button>
        <button class="crimson-rail-item crimson-rail-toggle" type="button" title={translate(railFolded() ? "Expand navigation" : "Collapse navigation")} aria-label={translate(railFolded() ? "Expand navigation" : "Collapse navigation")} aria-expanded={!railFolded()} onClick={toggle}>
          <Show when={railFolded()} fallback={<PanelLeftClose />}><PanelLeftOpen /></Show>
        </button>
      </div>
    </nav>
  );
}
