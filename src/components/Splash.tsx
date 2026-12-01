import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import logo from "../assets/crimsonrun-logo.webp";

export const SPLASH_DURATION_MS = 1320;

/** Fade in the wordmark, then reveal the app. */
export function Splash(props: { play: boolean; reduceMotion: boolean }) {
  const [visible, setVisible] = createSignal(true);
  createEffect(() => {
    if (!props.play) return;
    const reduced = props.reduceMotion || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const timer = setTimeout(() => setVisible(false), reduced ? 0 : SPLASH_DURATION_MS);
    onCleanup(() => clearTimeout(timer));
  });

  return (
    <Show when={visible()}>
      <div class="splash" data-play={props.play || undefined} aria-hidden="true">
        <img class="splash-logo" src={logo} width="420" height="161" alt="" draggable={false} />
      </div>
    </Show>
  );
}
