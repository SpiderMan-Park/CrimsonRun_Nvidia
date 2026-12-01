import {
  AppWindow,
  Eye,
  EyeOff,
  Flag,
  FolderOpen,
  Globe,
  Image,
  Info,
  Link,
  Monitor,
  ScanSearch,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Star,
  Trash2,
  WifiOff,
} from "./icons";
import { api } from "../lib/api";
import {
  copyLaunchLink,
  createShortcut,
  fetchArtwork,
  fetchDetails,
  patchGame,
  setDialog,
  setOffline,
  store,
  verify,
} from "../lib/store";
import type { Game } from "../lib/types";
import type { MenuItem } from "./ui/Menu";
import { translate } from "../lib/i18n";

/** A game's actions, opened by right-clicking it in the sidebar or the library. */
export function gameMenuItems(g: Game): MenuItem[] {
  return [
    {
      label: translate("Properties…"),
      icon: <SlidersHorizontal />,
      onSelect: () => setDialog({ type: "properties", id: g.id }),
    },
    {
      label: translate("Open game folder"),
      icon: <FolderOpen />,
      onSelect: () => void api.reveal(g.id, "folder"),
    },
    {
      label: translate("Check files"),
      icon: <ShieldCheck />,
      disabled: !!store.tasks[g.id],
      onSelect: () => void verify(g.id, "quick"),
    },
    {
      separatorBefore: true,
      label: g.favorite ? translate("Remove from favorites") : translate("Add to favorites"),
      icon: <Star />,
      onSelect: () => void patchGame(g.id, { favorite: !g.favorite }),
    },
    {
      label: g.completed ? translate("Mark as unfinished") : translate("Mark as finished"),
      icon: <Flag />,
      onSelect: () => void patchGame(g.id, { completed: !g.completed }),
    },
    {
      label: g.hidden ? translate("Show in library") : translate("Hide from library"),
      icon: g.hidden ? <Eye /> : <EyeOff />,
      onSelect: () => void patchGame(g.id, { hidden: !g.hidden }),
    },
    {
      label: translate("Change artwork…"),
      icon: <Image />,
      onSelect: () => setDialog({ type: "properties", id: g.id, tab: "artwork" }),
    },
    {
      label: translate("Find artwork online"),
      icon: <Sparkles />,
      disabled: !store.settings.steamgriddbKey,
      onSelect: () => void fetchArtwork(g.id, false),
    },
    {
      label: g.details ? translate("Refresh game details") : translate("Find game details"),
      icon: <Info />,
      disabled: !store.settings.igdbClientId || !store.settings.igdbClientSecret,
      onSelect: () => void fetchDetails(g.id),
    },
    {
      label: translate("Show executable"),
      icon: <ScanSearch />,
      onSelect: () => void api.reveal(g.id, "executable"),
    },
    ...(store.hostOs === "macos"
      ? []
      : [
          {
            label: translate("Create desktop shortcut"),
            icon: <Monitor />,
            separatorBefore: true,
            onSelect: () => void createShortcut(g.id, "desktop"),
          },
          {
            label: store.hostOs === "linux" ? translate("Add to applications menu") : translate("Add to Start menu"),
            icon: <AppWindow />,
            onSelect: () => void createShortcut(g.id, "startMenu"),
          },
        ]),
    {
      label: translate("Copy launch link"),
      icon: <Link />,
      separatorBefore: store.hostOs === "macos",
      onSelect: () => void copyLaunchLink(g.id),
    },
    ...(store.hostOs === "windows"
      ? [
          {
            label: g.offline ? translate("Allow online access") : translate("Block online access"),
            icon: g.offline ? <Globe /> : <WifiOff />,
            separatorBefore: true,
            onSelect: () => void setOffline(g.id, !g.offline),
          },
        ]
      : []),
    {
      label: translate("Remove from library…"),
      icon: <Trash2 />,
      danger: true,
      separatorBefore: true,
      onSelect: () => setDialog({ type: "remove", id: g.id }),
    },
  ];
}
