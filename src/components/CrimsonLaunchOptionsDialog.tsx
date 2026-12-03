import { createSignal, createUniqueId, For, Show } from "solid-js";
import { errorText } from "../lib/api";
import { translate } from "../lib/i18n";
import { saveCrimsonLaunchOptions } from "../lib/store";
import type { CrimsonLaunchOptions, CrimsonStatus } from "../lib/types";
import keyboard from "../assets/keyboard.svg";
import { TriangleAlert } from "./icons";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { Switch } from "./ui/Switch";

function SelectRow<T extends string | number>(props: {
  label: string;
  value: T;
  choices: { value: T; label: string }[];
  onChange: (value: T) => void;
  disabled?: boolean;
}) {
  const id = createUniqueId();
  return (
    <div class="setting-row">
      <label class="switch-label" for={id}>{props.label}</label>
      <select
        id={id}
        class="select-control"
        disabled={props.disabled}
        value={props.value}
        onChange={(event) => {
          const option = props.choices.find(({ value }) => String(value) === event.currentTarget.value);
          if (option) props.onChange(option.value);
        }}
      >
        <For each={props.choices}>
          {(item) => <option value={item.value} selected={item.value === props.value}>{item.label}</option>}
        </For>
      </select>
    </div>
  );
}

type Tuning = NonNullable<CrimsonLaunchOptions["tuning"]>;
const defaults: Tuning = {
  hud: 1, sharpen: 0, shadowLift: 0, vehicleCenter: false, mapSpeed: 50, mouseSpeed: 100, autoLimit: true,
};
const tierCap = (v: CrimsonLaunchOptions) =>
  v.console === "seriesS" ? 30 : v.seriesXOutput === "performance1080" ? 40 : 60;

function Range(props: {label: string; min?: number; max?: number; value: number; change: (value: number) => void}) {
  const id = createUniqueId();
  return (
    <label class="crimson-tuner" for={id}>
      <span>{props.label}</span>
      <input id={id} type="range" min={props.min ?? 0} max={props.max ?? 100} step="5"
        value={props.value} aria-valuetext={props.value + "%"} onInput={(e) => props.change(e.currentTarget.valueAsNumber)} />
      <output for={id}>{props.value}%</output>
    </label>
  );
}

export function CrimsonLaunchOptionsDialog(props: {
  gameId: string;
  initial: CrimsonLaunchOptions;
  recommended: CrimsonLaunchOptions;
  hardware: CrimsonStatus;
  custom: boolean;
  highPreset: boolean;
  previous?: CrimsonLaunchOptions;
  onUse: (custom: boolean) => void;
  onClose: () => void;
}) {
  const [options, setOptions] = createSignal({ ...props.initial });
  const [page, setPage] = createSignal(0);
  const [tuning, setTuning] = createSignal<Tuning>(props.initial.tuning ?? {
    ...defaults, autoLimit: !props.custom,
  });
  const tune = (patch: Partial<Tuning>) => setTuning((prev) => ({ ...prev, ...patch }));
  const custom = () => props.custom || options().seriesXOutput !== props.initial.seriesXOutput
    || (!props.highPreset && (options().console !== props.initial.console
      || options().frameGeneration !== props.initial.frameGeneration))
    || !!options().mfgUnlocker !== !!props.initial.mfgUnlocker;
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal("");
  const seriesX = () => options().console === "seriesX";
  const maxGeneration = () => props.hardware.frameGenerationLimit;
  const unavailableGeneration = () => options().frameGeneration > maxGeneration();
  const generationChoices = () => {
    const maximum = maxGeneration();
    const choices: { value: number; label: string }[] = [{ value: 1, label: translate("Off") }];
    for (let n = 2; n <= maximum; n++) choices.push({ value: n, label: `${n}×` });
    if (unavailableGeneration()) {
      const saved = options().frameGeneration;
      choices.push({ value: saved, label: translate("{count}× (unavailable)", { count: saved }) });
    }
    return choices;
  };
  const change = (patch: Partial<CrimsonLaunchOptions>) => {
    if (saving()) return;
    setError("");
    setOptions((previous) => ({ ...previous, ...patch }));
  };
  async function save() {
    if (saving() || unavailableGeneration()) return;
    setError("");
    setSaving(true);
    try {
      // Shared preferences do not replace the saved custom graphics profile.
      const manual = custom();
      const current = options();
      const graphics = !manual && props.previous ? props.previous : current;
      const preferences = { ...tuning() };
      if (props.highPreset && !manual) {
        preferences.highPreset = { console: current.console, frameGeneration: current.frameGeneration };
      }
      await saveCrimsonLaunchOptions(props.gameId, {
        ...graphics, borderless: current.borderless, mouseInvertY: current.mouseInvertY,
        tuning: preferences, frameRateLimit: preferences.autoLimit ? tierCap(graphics) : current.frameRateLimit,
      });
      props.onUse(manual);
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog
      title={translate("Game settings")}
      size="md"
      class="crimson-launch-options"
      busy={saving()}
      onClose={props.onClose}
      footer={
        <>
          <Button variant="ghost" disabled={saving()} onClick={() => {
            if (page() === 0) {
              tune({ sharpen: 0, shadowLift: 0, autoLimit: true });
              change({ ...(props.custom ? props.recommended : props.initial), mfgUnlocker: false,
                ...(props.highPreset ? { console: "seriesX" as const, frameGeneration: 1 } : {}),
                borderless: false, mouseInvertY: options().mouseInvertY });
            } else if (page() === 1) tune({ hud: 1 });
            else {
              tune({ mouseSpeed: 100, mapSpeed: 50, vehicleCenter: false });
              change({ mouseInvertY: false });
            }
          }}>{translate("Reset this page")}</Button>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" disabled={saving()} onClick={props.onClose}>{translate("Cancel")}</Button>
          <Button variant="primary" loading={saving()} disabled={unavailableGeneration()} onClick={() => void save()}>{translate("Save and use")}</Button>
        </>
      }
    >
      <nav class="crimson-pages" aria-label={translate("Game settings")}>
        <For each={["Graphics & frame rate", "Status bar", "Mouse & camera"] as const}>{(text, i) =>
          <button type="button" aria-pressed={page() === i()} disabled={saving()} onClick={() => setPage(i())}>{translate(text)}</button>
        }</For>
      </nav>
      <Show when={page() === 0}>
      <fieldset class="crimson-launch-option-group" disabled={saving()} aria-label={translate("Graphics settings")}>
        <SelectRow<CrimsonLaunchOptions["console"]>
          label={translate("Console profile")}
          value={options().console}
          choices={[
            { value: "seriesS", label: translate("Series S") },
            { value: "seriesX", label: translate("Series X") },
          ]}
          onChange={(console) => change({ console })}
        />
        <Show when={seriesX()}>
          <SelectRow<CrimsonLaunchOptions["seriesXOutput"]>
            label={translate("Output resolution")}
            value={options().seriesXOutput}
            choices={[
              { value: "performance1080", label: translate("1080p output target") },
              { value: "dynamic1440", label: translate("Dynamic · 1440p output") },
              { value: "original", label: translate("Original game output") },
            ]}
            onChange={(seriesXOutput) => change({ seriesXOutput })}
          />
        </Show>
        <SelectRow
          label={translate("Window mode")}
          value={options().borderless ? "borderless" : "windowed"}
          choices={[
            { value: "windowed", label: translate("Windowed") },
            { value: "borderless", label: translate("Borderless fullscreen") },
          ]}
          onChange={(mode) => change({ borderless: mode === "borderless" })}
        />
        <SelectRow
          label={translate("Render frame rate limit")}
          value={tuning().autoLimit ? -1 : options().frameRateLimit}
          choices={[
            { value: -1, label: translate("By tier · {fps} FPS", {fps: props.highPreset && !custom() ? 60 : tierCap(options())}) },
            { value: 30, label: "30 FPS" }, { value: 40, label: "40 FPS" },
            { value: 60, label: "60 FPS" }, { value: 0, label: translate("Unlimited") },
          ]}
          onChange={(cap) => {
            tune({autoLimit: cap === -1});
            change({ frameRateLimit: cap === -1 ? tierCap(options()) : cap });
          }}
        />
        <SelectRow
          label={translate("NVIDIA frame generation")}
          value={options().frameGeneration}
          choices={generationChoices()}
          disabled={maxGeneration() === 1 && !unavailableGeneration()}
          onChange={(value) => change({ frameGeneration: value, mfgUnlocker: false })}
        />
        <Show when={options().frameGeneration > 1 && !unavailableGeneration()}>
          <p class="crimson-launch-option-note">{translate("Starts when native rendering holds near 60 FPS. Pauses when frame times become unstable.")}</p>
        </Show>
        <Show when={maxGeneration() === 1 || unavailableGeneration()}>
          <p class="crimson-launch-option-note" role={unavailableGeneration() ? "alert" : undefined}>
            {translate(unavailableGeneration() ? "This NVIDIA frame generation multiplier is unavailable on this GPU."
              : "This GPU does not support NVIDIA frame generation in Crimson.")}
          </p>
        </Show>
        <p class="crimson-launch-option-note">{translate("Low / medium / high cap rendered frames at 30 / 40 / 60 FPS. Actual rates depend on the scene.")}</p>
        <div class="crimson-filters">
          <Range label={translate("Sharpening")} value={tuning().sharpen} change={sharpen => tune({sharpen})} />
          <Range label={translate("Shadow lift")} value={tuning().shadowLift} change={shadowLift => tune({shadowLift})} />
        </div>
        <p class="crimson-launch-option-note">{translate("Scene sharpening is off at 0%. NIS is only used after DLSS upscaling.")}</p>
      </fieldset>
      </Show>
      <Show when={page() === 1}>
        <div class="crimson-hud-preview" aria-hidden="true">
          <span>{translate("Preview")}</span>
            <Show when={tuning().hud !== 0}><output>60.0 FPS   16.7 ms{options().frameGeneration > 1 && `   FG ×${options().frameGeneration}   ~${(60 * options().frameGeneration).toFixed(1)} FPS`}{tuning().hud === 2 && "   VRAM 5.6/7.2G"}</output></Show>
        </div>
        <fieldset class="crimson-launch-option-group" disabled={saving()} aria-label={translate("Status bar")}>
          <SelectRow label={translate("Top right")} value={tuning().hud}
            choices={[
              {value: 0, label: translate("Off")}, {value: 1, label: translate("FPS and frame time")},
              {value: 2, label: translate("Include VRAM usage")},
            ]} onChange={(hud) => tune({hud})} />
          <p class="crimson-launch-option-note">{translate("FPS counts rendered frames. Active frame generation is shown separately. F3 cycles views for this session.")}</p>
          <p class="crimson-launch-option-note">{translate("Amber indicates low system memory or VRAM usage over budget.")}</p>
        </fieldset>
      </Show>
      <Show when={page() === 2}>
        <div class="crimson-input-intro">
          <img src={keyboard} alt="" />
          <p>{translate("Move the mouse to look around. Menus and switching windows free the cursor. Edit actions under Key bindings.")}</p>
        </div>
        <fieldset class="crimson-launch-option-group" disabled={saving()} aria-label={translate("Mouse & camera")}>
          <Range label={translate("Camera sensitivity")} min={25} max={300} value={tuning().mouseSpeed} change={mouseSpeed => tune({mouseSpeed})} />
          <Range label={translate("Map pan speed (keys)")} min={10} value={tuning().mapSpeed} change={mapSpeed => tune({mapSpeed})} />
          <Switch label={translate("Invert vertical mouse look")} checked={options().mouseInvertY}
            onChange={(mouseInvertY) => change({ mouseInvertY })} disabled={saving()} />
          <Switch label={translate("Recenter camera in vehicles")} checked={tuning().vehicleCenter}
            onChange={(vehicleCenter) => tune({vehicleCenter})} disabled={saving()} />
        </fieldset>
      </Show>
      <div class="crimson-settings-summary" role="status">
        {translate(custom() ? "Next launch · Custom graphics" : "Next launch · Keeps the current preset")}
      </div>
      <Show when={error()}><p class="crimson-alert" role="alert"><TriangleAlert />{error()}</p></Show>
    </Dialog>
  );
}
