use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::antivirus::ScanSummary;
use crate::verify::{CheckStatus, VerifyMode};

/// A game in the library.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub id: String,
    pub name: String,
    /// The folder that holds the game's files. Verification covers everything under it.
    pub install_dir: PathBuf,
    /// Absolute path of the executable CrimsonRun starts.
    pub executable: PathBuf,
    #[serde(default)]
    pub launch_args: String,
    /// Folder the game starts in. `None` means the executable's own folder.
    #[serde(default)]
    pub working_dir: Option<PathBuf>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default, alias = "scarlettLaunchOptions", skip_serializing_if = "Option::is_none")]
    pub crimson_launch_options: Option<CrimsonLaunchOptions>,
    #[serde(default)]
    pub artwork: Artwork,
    #[serde(default)]
    pub favorite: bool,
    pub added_at: u64,
    #[serde(default)]
    pub last_played: Option<u64>,
    #[serde(default)]
    pub playtime_secs: u64,
    #[serde(default)]
    pub sessions: u32,
    #[serde(default)]
    pub last_verification: Option<VerificationSummary>,
    /// Where the game keeps its save files, if the user has set or confirmed it.
    #[serde(default)]
    pub save_dir: Option<PathBuf>,
    /// Back up `save_dir` before the first launch and after every session.
    #[serde(default = "yes")]
    pub backup_saves: bool,
    #[serde(default)]
    pub last_scan: Option<ScanSummary>,
    /// The user's own labels, e.g. "Ported" or "Co-op".
    #[serde(default)]
    pub tags: Vec<String>,
    /// Left out of the library unless the Hidden filter is on.
    #[serde(default)]
    pub hidden: bool,
    /// The user has finished the game.
    #[serde(default)]
    pub completed: bool,
    /// Past play sessions, oldest first, at most [`MAX_HISTORY`].
    #[serde(default)]
    pub history: Vec<PlaySession>,
    /// Alternative ways to start the game (e.g. DX11, DX12, modded).
    #[serde(default)]
    pub profiles: Vec<LaunchProfile>,
    /// The profile Play uses; `None` is the game's own launch settings.
    #[serde(default)]
    pub active_profile: Option<String>,
    /// Description, genres and more from IGDB.
    #[serde(default)]
    pub details: Option<GameDetails>,
    /// Show this game on the user's Discord profile while it runs.
    #[serde(default = "yes")]
    pub show_on_discord: bool,
    /// A firewall rule blocks the game's programs from going online.
    #[serde(default)]
    pub offline: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CrimsonConsole {
    SeriesS,
    SeriesX,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CrimsonSeriesXOutput {
    Performance1080,
    Dynamic1440,
    Original,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrimsonLaunchOptions {
    pub console: CrimsonConsole,
    pub series_x_output: CrimsonSeriesXOutput,
    /// Displayed frames per original frame. One means frame generation is off.
    pub frame_generation: u8,
    #[serde(default)]
    pub mfg_unlocker: bool,
    /// Maximum original frames per second. Zero means unlimited.
    pub frame_rate_limit: u8,
    pub borderless: bool,
    // Read the previous library schema, including false, without exposing a toggle.
    #[serde(default, rename = "mouseLook", skip_serializing, deserialize_with = "discard_mouse_flag")]
    pub legacy_mouse: (),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<ClientTuning>,
    pub mouse_invert_y: bool,
}

fn discard_mouse_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<(), D::Error> {
    bool::deserialize(d).map(|_| ())
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct ClientTuning {
    pub hud: u8,
    pub sharpen: u8,
    pub shadow_lift: u8,
    pub vehicle_center: bool,
    pub map_speed: u8,
    pub mouse_speed: u16,
    pub auto_limit: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high_preset: Option<HighPreset>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HighPreset {
    pub console: CrimsonConsole,
    pub frame_generation: u8,
}

impl Default for ClientTuning {
    fn default() -> Self {
        Self {
            hud: 1, sharpen: 0, shadow_lift: 0, vehicle_center: false,
            map_speed: 50, mouse_speed: 100, auto_limit: true, high_preset: None,
        }
    }
}

impl CrimsonLaunchOptions {
    pub fn without_frame_generation(self) -> Self {
        Self { frame_generation: 1, mfg_unlocker: false, ..self }
    }
}

/// How many past sessions a game keeps.
pub const MAX_HISTORY: usize = 500;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlaySession {
    pub start: u64,
    pub end: u64,
}

/// A named variation of how a game starts. Empty fields fall back to the game's own settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LaunchProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub launch_args: String,
    #[serde(default)]
    pub executable: Option<PathBuf>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GameDetails {
    pub igdb_id: Option<u64>,
    pub summary: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    /// Unix seconds.
    pub release_date: Option<i64>,
    pub developer: Option<String>,
    /// Typical time to finish the main story, in seconds.
    pub time_to_beat: Option<u64>,
    /// Time to complete everything, in seconds.
    pub time_to_complete: Option<u64>,
    pub url: Option<String>,
}

impl Game {
    /// This game as the given launch profile starts it: the profile's options, executable and
    /// environment replace the game's own where set.
    pub fn with_profile(&self, profile_id: Option<&str>) -> Game {
        let mut game = self.clone();
        let Some(profile) = profile_id.and_then(|id| self.profiles.iter().find(|p| p.id == id)) else {
            return game;
        };
        game.launch_args = profile.launch_args.clone();
        if let Some(exe) = &profile.executable {
            game.executable = exe.clone();
        }
        for var in &profile.env {
            game.env.retain(|v| v.key != var.key);
            game.env.push(var.clone());
        }
        game
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
}

/// Paths of the artwork CrimsonRun keeps for a game, in its own data folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artwork {
    /// Wide hero image shown behind the game's title (ideally 1920x620 or larger).
    pub banner: Option<PathBuf>,
    /// Portrait cover shown in the library grid (ideally 600x900).
    pub cover: Option<PathBuf>,
    /// Transparent logo that replaces the title text on the banner.
    pub logo: Option<PathBuf>,
    /// Square icon shown in the sidebar.
    pub icon: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ArtworkKind {
    Banner,
    Cover,
    Logo,
    Icon,
}

impl ArtworkKind {
    pub const ALL: [ArtworkKind; 4] = [Self::Banner, Self::Cover, Self::Logo, Self::Icon];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Banner => "banner",
            Self::Cover => "cover",
            Self::Logo => "logo",
            Self::Icon => "icon",
        }
    }
}

impl Artwork {
    pub fn get(&self, kind: ArtworkKind) -> Option<&PathBuf> {
        match kind {
            ArtworkKind::Banner => self.banner.as_ref(),
            ArtworkKind::Cover => self.cover.as_ref(),
            ArtworkKind::Logo => self.logo.as_ref(),
            ArtworkKind::Icon => self.icon.as_ref(),
        }
    }

    pub fn set(&mut self, kind: ArtworkKind, path: Option<PathBuf>) {
        let slot = match kind {
            ArtworkKind::Banner => &mut self.banner,
            ArtworkKind::Cover => &mut self.cover,
            ArtworkKind::Logo => &mut self.logo,
            ArtworkKind::Icon => &mut self.icon,
        };
        *slot = path;
    }
}

/// The outcome of the most recent verification, kept with the game.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationSummary {
    pub at: u64,
    pub mode: VerifyMode,
    pub status: CheckStatus,
    pub files_checked: u64,
    pub missing: u64,
    pub modified: u64,
    pub duration_ms: u64,
}

/// What the user confirms in the Add game dialog.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewGame {
    pub name: String,
    pub install_dir: PathBuf,
    pub executable: PathBuf,
    #[serde(default)]
    pub launch_args: String,
}

/// Fields the user can change in a game's properties. `None` leaves a field as it is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GamePatch {
    pub name: Option<String>,
    pub executable: Option<PathBuf>,
    pub launch_args: Option<String>,
    /// `Some(None)` clears the working folder.
    #[serde(default, with = "double_option")]
    pub working_dir: Option<Option<PathBuf>>,
    pub env: Option<Vec<EnvVar>>,
    pub favorite: Option<bool>,
    /// `Some(None)` forgets the save folder.
    #[serde(default, with = "double_option")]
    pub save_dir: Option<Option<PathBuf>>,
    pub backup_saves: Option<bool>,
    pub tags: Option<Vec<String>>,
    pub hidden: Option<bool>,
    pub completed: Option<bool>,
    pub profiles: Option<Vec<LaunchProfile>>,
    /// `Some(None)` returns to the game's own launch settings.
    #[serde(default, with = "double_option")]
    pub active_profile: Option<Option<String>>,
    pub show_on_discord: Option<bool>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D, T>(de: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Option::<T>::deserialize(de).map(Some)
    }
}
