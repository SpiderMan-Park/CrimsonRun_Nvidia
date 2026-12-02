//! Reads and edits the keyboard and mouse profile used by the game.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ::crimson_controls::{FILE_NAME, Input, Profile, TITLE_SHA256, key_name, key_names};
use crimsonrun_core::model::Game;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{crimson, crimson_portable};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keymap {
    unavailable: Option<&'static str>,
    config_path: Option<PathBuf>,
    warning: Option<String>,
    actions: Vec<Keys>,
    supported_keys: Vec<String>,
}

#[derive(Serialize)]
struct Keys {
    id: &'static str,
    label: &'static str,
    chinese: &'static str,
    controller: &'static str,
    keys: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Edit {
    Assign { input: String, index: usize, key: String },
    RemoveAlternate { input: String },
    Reset,
}

pub fn read(game: Option<&Game>) -> Keymap {
    let Some(game) = game.filter(|game| crimson::is_crimson(game)) else {
        return display(&Profile::default(), None, Some("chooseFolder"), None);
    };
    let Some(path) = config_path(game) else {
        return display(&Profile::default(), None, Some("compatibility"), None);
    };
    let (profile, warning) = load(&path);
    display(&profile, Some(path), None, warning)
}

pub fn save(game: &Game, edit: Edit) -> Result<Keymap, String> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _lock = WRITING.lock().unwrap_or_else(|error| error.into_inner());
    let path = config_path(game).ok_or("This installation does not support editing controller bindings.")?;
    let profile = write_profile(&path, edit)?;
    Ok(display(&profile, Some(path), None, None))
}

fn write_profile(path: &Path, edit: Edit) -> Result<Profile, String> {
    let mut profile = load(path).0;
    let input = |name: &str| Input::named(name).ok_or_else(|| format!("Unknown controller input · {name}"));
    match edit {
        Edit::Assign { input: name, index, key } => profile.assign(input(&name)?, index, Some(&key))?,
        Edit::RemoveAlternate { input: name } => profile.assign(input(&name)?, 1, None)?,
        Edit::Reset => profile = Profile::default(),
    }
    let write = || -> io::Result<()> {
        let mut file = NamedTempFile::new_in(path.parent().expect("profile in the game folder"))?;
        file.write_all(profile.to_ini().as_bytes())?;
        file.as_file().sync_all()?;
        file.persist(path).map_err(|error| error.error)?;
        Ok(())
    };
    write().map_err(|error| format!("{} · {error}", path.display()))?;
    Ok(profile)
}

fn config_path(game: &Game) -> Option<PathBuf> {
    if !crimson::is_crimson(game) {
        return None;
    }
    let engine = crimson::find_engine(&game.install_dir)?;
    let title = game.install_dir.join("game_scarlett_master.exe");
    (crimson_portable::planned_keyboard_profile(&engine)
        && digest(&title).is_ok_and(|hash| hash == TITLE_SHA256))
        .then(|| game.install_dir.join(FILE_NAME))
}

fn digest(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

fn load(path: &Path) -> (Profile, Option<String>) {
    let parsed = match fs::read_to_string(path) {
        Ok(text) => Profile::parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Profile::default()),
        Err(error) => Err(error.to_string()),
    };
    match parsed {
        Ok(profile) => (profile, None),
        Err(error) => (Profile::default(), Some(error)),
    }
}

fn display(profile: &Profile, config_path: Option<PathBuf>, unavailable: Option<&'static str>, warning: Option<String>) -> Keymap {
    let actions = Input::ALL.iter().map(|&input| {
        let binding = input.binding();
        Keys {
            id: binding.name,
            label: binding.label,
            chinese: binding.chinese,
            controller: binding.controller,
            keys: profile.keys(input).iter().copied().map(key_name).collect(),
        }
    }).collect();
    Keymap { unavailable, config_path, warning, actions, supported_keys: key_names().collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_writes_the_runtime_file_and_rejects_conflicts_without_overwriting_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let assign = |key: &str| Edit::Assign { input: "Y".into(), index: 0, key: key.into() };
        write_profile(&path, assign("E")).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(Profile::parse(&written).unwrap().keys(Input::Y), b"E");
        assert!(write_profile(&path, assign("Space")).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), written);
        write_profile(&path, Edit::Reset).unwrap();
        assert_eq!(load(&path).0, Profile::default());
    }
}
