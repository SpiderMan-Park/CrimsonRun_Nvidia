import { open } from "@tauri-apps/plugin-dialog";
import { Show } from "solid-js";
import { translate } from "../lib/i18n";
import { saveSettings, store } from "../lib/store";
import { FolderOpen } from "./icons";
import { Button } from "./ui/Button";
import { SettingRow } from "./ui/Switch";

export function BackupCopyFolder(props: { compact?: boolean; disabled?: boolean }) {
  const chooseFolder = async () => {
    const picked = await open({
      directory: true,
      title: translate(props.compact ? "Choose an extra backup folder" : "Choose a synced folder for save backups"),
    });
    if (typeof picked === "string") await saveSettings({ cloudBackupDir: picked });
  };
  const folder = () => store.settings.cloudBackupDir.trim();
  return (
    <SettingRow
      label={translate(props.compact ? "Extra backup folder" : "Cloud backup folder")}
      description={
        folder()
          ? <span class="settings-folder-path" title={folder()}>{folder()}</span>
          : translate(props.compact
            ? "Copy each save backup to another folder."
            : "Choose a folder that OneDrive, Dropbox, Google Drive or Syncthing syncs. CrimsonRun copies every save backup there.")
      }
    >
      <div class="input-row">
        <Show when={folder()}>
          <Button variant="ghost" disabled={props.disabled} onClick={() => void saveSettings({ cloudBackupDir: "" })}>
            {translate(props.compact ? "Remove" : "Stop")}
          </Button>
        </Show>
        <Button icon={<FolderOpen />} disabled={props.disabled} onClick={() => void chooseFolder()}>
          {translate(folder() ? "Change" : "Choose")}
        </Button>
      </div>
    </SettingRow>
  );
}
