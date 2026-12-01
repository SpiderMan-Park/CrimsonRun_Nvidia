import { ArrowUpRight, Bug, Star, X } from "./icons";
import { Show } from "solid-js";
import { api } from "../lib/api";
import { saveSettings, setDialog, store } from "../lib/store";
import logo from "../assets/crimsonrun-logo.webp";
import { Button, IconButton } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { translate } from "../lib/i18n";

/** Shown once, the first time CrimsonRun opens. */
export function WelcomeDialog() {
  const close = () => {
    setDialog(null);
    void saveSettings({ welcomeSeen: true });
  };

  return (
    <Dialog title={translate("Welcome to CrimsonRun")} onClose={close} size="md" bare class="welcome">
      <IconButton label={translate("Close")} size="sm" class="welcome-close" onClick={close}>
        <X />
      </IconButton>

      <div class="welcome-body">
        <div class="welcome-mark" aria-hidden="true">
          <img src={logo} width="236" height="90" alt="" draggable={false} />
        </div>
        <h2 class="welcome-title">
          {translate("Welcome to CrimsonRun")}
          <span class="welcome-beta">{translate("Beta")}</span>
        </h2>
        <p class="welcome-text">
          {translate("Thank you for installing CrimsonRun. It is still in beta, so you may run into the occasional bug.")}
        </p>
      </div>

      <Show when={store.repository}>
        {(repository) => (
          <div class="welcome-links">
            <button type="button" class="welcome-link" onClick={() => void api.openLink(`${repository()}/issues/new/choose`)}>
              <Bug />
              <span class="welcome-link-copy">
                <span class="welcome-link-title">{translate("Report a bug")}</span>
                <span class="welcome-link-text">{translate("Tell us on GitHub and we'll fix it.")}</span>
              </span>
              <ArrowUpRight class="welcome-link-arrow" />
            </button>
            <button type="button" class="welcome-link" onClick={() => void api.openLink(repository())}>
              <Star />
              <span class="welcome-link-copy">
                <span class="welcome-link-title">{translate("Star on GitHub")}</span>
                <span class="welcome-link-text">{translate("It helps others find CrimsonRun.")}</span>
              </span>
              <ArrowUpRight class="welcome-link-arrow" />
            </button>
          </div>
        )}
      </Show>

      <div class="welcome-footer">
        <Button variant="primary" size="lg" onClick={close}>
          {translate("Get started")}
        </Button>
      </div>
    </Dialog>
  );
}
