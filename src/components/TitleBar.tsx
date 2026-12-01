import { getCurrentWindow } from "@tauri-apps/api/window";
import { ArrowDownToLine } from "./icons";
import { Show } from "solid-js";
import { setDialog } from "../lib/store";
import { updater } from "../lib/updater";
import { BrandMark } from "./BrandMark";
import { translate } from "../lib/i18n";

/** The window's own title bar: drag area, update notice and window controls. */
export function TitleBar() {
  const win = getCurrentWindow();

  return (
    <header class="titlebar" data-tauri-drag-region>
      <div class="titlebar-brand" data-tauri-drag-region>
        <BrandMark class="titlebar-mark" />
      </div>
      <div class="titlebar-spacer" data-tauri-drag-region />
      <Show when={updater.available()}>
        {(update) => (
          <button type="button" class="titlebar-update" onClick={() => setDialog({ type: "update" })}>
            <ArrowDownToLine />
            <span>{translate("Update to {version}", { version: update().version })}</span>
          </button>
        )}
      </Show>
      <div class="window-controls">
        <button type="button" class="window-control" aria-label={translate("Minimize")} onClick={() => void win.minimize()}>
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M1 5h8" />
          </svg>
        </button>
        <button type="button" class="window-control window-close" aria-label={translate("Close")} onClick={() => void win.close()}>
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M1.5 1.5l7 7M8.5 1.5l-7 7" />
          </svg>
        </button>
      </div>
    </header>
  );
}
