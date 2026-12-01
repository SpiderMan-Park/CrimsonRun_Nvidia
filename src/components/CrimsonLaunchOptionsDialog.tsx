import { createSignal, createUniqueId, For, Show } from "solid-js";
import { errorText } from "../lib/api";
import { translate } from "../lib/i18n";
import { saveCrimsonLaunchOptions } from "../lib/store";
import type { CrimsonLaunchOptions, CrimsonStatus } from "../lib/types";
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

export function CrimsonLaunchOptionsDialog(props: {
  gameId: string;
  initial: CrimsonLaunchOptions;
  recommended: CrimsonLaunchOptions;
  hardware: CrimsonStatus;
  onUse: () => void;
  onClose: () => void;
}) {
  const [options, setOptions] = createSignal({ ...props.initial });
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal("");
  const seriesX = () => options().console === "seriesX";
  const maxGeneration = () => seriesX() ? 1 : props.hardware.frameGenerationLimit;
  const unavailableGeneration = () => options().frameGeneration > maxGeneration();
  const generationChoices = () => {
    const maximum = maxGeneration();
    const choices = [{ value: 1, label: translate("Off") }];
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
      await saveCrimsonLaunchOptions(props.gameId, options());
      props.onUse();
    } catch (failure) {
      setError(errorText(failure));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Dialog
      title={translate("Launch options")}
      size="md"
      class="crimson-launch-options"
      busy={saving()}
      onClose={props.onClose}
      footer={
        <>
          <Button variant="ghost" disabled={saving()} onClick={() => change(props.recommended)}>{translate("Load the recommended configuration")}</Button>
          <div class="dialog-footer-spacer" />
          <Button variant="secondary" disabled={saving()} onClick={props.onClose}>{translate("Cancel")}</Button>
          <Button variant="primary" loading={saving()} disabled={unavailableGeneration()} onClick={() => void save()}>{translate("Save and use")}</Button>
        </>
      }
    >
      <fieldset class="crimson-launch-option-group" disabled={saving()}>
        <legend>{translate("Graphics settings")}</legend>
        <SelectRow<CrimsonLaunchOptions["console"]>
          label={translate("Console profile")}
          value={options().console}
          choices={[
            { value: "seriesS", label: translate("Series S") },
            { value: "seriesX", label: translate("Series X") },
          ]}
          onChange={(console) => change(console === "seriesX" ? { console, frameGeneration: 1 } : { console })}
        />
        <Show when={seriesX()}>
          <SelectRow<CrimsonLaunchOptions["seriesXOutput"]>
            label={translate("Output resolution")}
            value={options().seriesXOutput}
            choices={[
              { value: "dynamic1440", label: translate("Dynamic · 1440p output") },
              { value: "original", label: translate("Original game output") },
            ]}
            onChange={(seriesXOutput) => change({ seriesXOutput })}
          />
        </Show>
        <SelectRow
          label={translate("NVIDIA frame generation")}
          value={options().frameGeneration}
          choices={generationChoices()}
          disabled={maxGeneration() === 1 && !unavailableGeneration()}
          onChange={(frameGeneration) => change({ frameGeneration })}
        />
        <Show when={seriesX() || maxGeneration() === 1 || unavailableGeneration()}>
          <p class="crimson-launch-option-note" role={unavailableGeneration() ? "alert" : undefined}>
            {translate(unavailableGeneration() ? "This NVIDIA frame generation multiplier is unavailable on this GPU."
              : seriesX() ? "NVIDIA frame generation requires Series S in Crimson."
                : "This GPU does not support NVIDIA frame generation in Crimson.")}
          </p>
        </Show>
        <SelectRow
          label={translate("Render frame rate limit")}
          value={options().frameRateLimit}
          choices={[
            { value: 0, label: translate("Unlimited") },
            { value: 30, label: "30 FPS" },
            { value: 40, label: "40 FPS" },
            { value: 60, label: "60 FPS" },
          ]}
          onChange={(frameRateLimit) => change({ frameRateLimit })}
        />
      </fieldset>
      <fieldset class="crimson-launch-option-group" disabled={saving()}>
        <legend>{translate("Display and input")}</legend>
        <SelectRow
          label={translate("Window mode")}
          value={options().borderless ? "borderless" : "windowed"}
          choices={[
            { value: "windowed", label: translate("Windowed") },
            { value: "borderless", label: translate("Borderless fullscreen") },
          ]}
          onChange={(mode) => change({ borderless: mode === "borderless" })}
        />
        <Switch label={translate("Mouse look (F2 to capture)")} checked={options().mouseLook}
          onChange={(mouseLook) => change({ mouseLook })} disabled={saving()} />
        <Switch label={translate("Invert vertical mouse look")} checked={options().mouseInvertY}
          onChange={(mouseInvertY) => change({ mouseInvertY })} disabled={saving() || !options().mouseLook} />
      </fieldset>
      <Show when={error()}><p class="crimson-alert" role="alert"><TriangleAlert />{error()}</p></Show>
    </Dialog>
  );
}
