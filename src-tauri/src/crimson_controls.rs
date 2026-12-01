//! Read-only list of installed bindings and the bundled defaults.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crimsonrun_core::model::Game;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{crimson, crimson_portable};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalogue {
    title_sha256: String,
    special: BTreeMap<u8, String>,
    actions: Vec<Action>,
}

#[derive(Deserialize)]
struct Action {
    id: String,
    label: String,
    scope: u8,
    defaults: Vec<u8>,
}

static CATALOGUE: LazyLock<Catalogue> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/crimson-controls.json"))
        .expect("the bundled Crimson controls catalogue")
});

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Keymap {
    unavailable: Option<&'static str>,
    config_path: Option<PathBuf>,
    source: Option<&'static str>,
    warning: Option<String>,
    actions: Vec<Keys>,
}

#[derive(Serialize)]
struct Keys {
    id: String,
    label: String,
    scope: u8,
    keys: Vec<String>,
}

impl Keymap {
    fn unavailable(reason: &'static str) -> Self {
        Self {
            unavailable: Some(reason),
            config_path: None,
            source: None,
            warning: None,
            actions: Vec::new(),
        }
    }
}

pub fn read(game: Option<&Game>) -> Keymap {
    let Some(game) = game.filter(|game| crimson::is_crimson(game)) else {
        return Keymap::unavailable("chooseFolder");
    };
    if crimson::portable_env(game, "CRIMSON_KBM_LAYOUT").is_some_and(|v| v != "gta5") {
        return Keymap::unavailable("compatibility");
    }
    read_installation(game, &CATALOGUE)
}

fn read_installation(game: &Game, catalogue: &Catalogue) -> Keymap {
    // Use the executable in the folder that the launcher would select.
    // The library entry can still have the earlier filename.
    let verified = crimson::find_engine(&game.install_dir)
        .is_some_and(|engine| crimson_portable::planned_engine_hash(&engine).is_some())
        && digest(&game.install_dir.join("game_scarlett_master.exe"))
            .is_ok_and(|value| value.eq_ignore_ascii_case(&catalogue.title_sha256));
    let config_path = verified.then(|| {
        crimson::portable_env(game, "CRIMSON_MNK_BINDINGS")
            .filter(|path| !path.is_empty())
            .map(|path| game.install_dir.join(path))
            .unwrap_or_else(|| game.install_dir.join("bindings.ini"))
    });
    let defaults = || catalogue.actions.iter().map(|a| a.defaults.clone()).collect();
    let (keys, source, warning) = match &config_path {
        Some(config) => match fs::read_to_string(config) {
            Ok(text) => match parse(&text, catalogue) {
                Ok(keys) => (keys, "config", None),
                Err(error) => (defaults(), "defaults", Some(error)),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (defaults(), "defaults", None),
            Err(error) => (defaults(), "defaults", Some(error.to_string())),
        },
        None => (defaults(), "reference", None),
    };
    let mut actions = catalogue
        .actions
        .iter()
        .zip(keys)
        .map(|(action, keys)| Keys {
            id: action.id.clone(),
            label: action.label.clone(),
            scope: action.scope,
            keys: keys.into_iter().map(|vk| key_name(vk, catalogue)).collect(),
        })
        .collect::<Vec<_>>();
    if !verified || crimson::portable_env(game, "CRIMSON_MOUSE_LOOK").is_none_or(|v| v != "0") {
        actions.push(Keys {
            id: "MouseLook".into(),
            label: "移动鼠标环顾".into(),
            scope: 127,
            keys: vec!["MouseMove".into()],
        });
        actions.push(Keys {
            id: "MouseCapture".into(),
            label: "捕获或释放鼠标".into(),
            scope: 255,
            keys: vec!["F2".into()],
        });
    }

    Keymap {
        unavailable: None,
        config_path,
        source: Some(source),
        warning,
        actions,
    }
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
    Ok(hash.finalize().iter().map(|b| format!("{b:02X}")).collect())
}

fn key_name(vk: u8, catalogue: &Catalogue) -> String {
    catalogue
        .special
        .get(&vk)
        .cloned()
        .unwrap_or_else(|| char::from(vk).to_string())
}

fn parse_key(value: &str, catalogue: &Catalogue) -> Option<u8> {
    let upper = value.trim().to_ascii_uppercase();
    let code = match upper.as_bytes() {
        [key] if key.is_ascii_uppercase() => *key,
        _ if upper.starts_with("0X") => match u8::from_str_radix(&upper[2..], 16).ok()? {
            0xA0 | 0xA1 => 0x10,
            0xA2 | 0xA3 => 0x11,
            0xA4 | 0xA5 => 0x12,
            other => other,
        },
        _ => {
            *catalogue
                .special
                .iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(&upper))?
                .0
        }
    };
    (code.is_ascii_uppercase() || catalogue.special.contains_key(&code)).then_some(code)
}

fn parse(text: &str, catalogue: &Catalogue) -> Result<Vec<Vec<u8>>, String> {
    let actions = &catalogue.actions;
    let mut keys: Vec<_> = actions.iter().map(|row| row.defaults.clone()).collect();
    for (line_no, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let invalid = || format!("bindings.ini · line {} · {line}", line_no + 1);
        let (name, value) = line.split_once('=').ok_or_else(invalid)?;
        let name = name.trim();
        if name.eq_ignore_ascii_case("Sensitivity") {
            value
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(invalid)?;
            continue;
        }
        let (prefix, name) = name.split_once('.').ok_or_else(invalid)?;
        if !prefix.eq_ignore_ascii_case("Action") {
            return Err(invalid());
        }
        let index = actions
            .iter()
            .position(|row| row.id.eq_ignore_ascii_case(name))
            .ok_or_else(invalid)?;
        keys[index] = value
            .split(',')
            .map(|s| parse_key(s, catalogue).ok_or_else(invalid))
            .collect::<Result<_, _>>()?;
    }

    for (index, row) in actions.iter().enumerate() {
        let mut seen = HashSet::new();
        for &vk in &keys[index] {
            if !seen.insert(vk) {
                return Err(format!("{} · {}", row.id, key_name(vk, catalogue)));
            }
            for (right, other) in actions.iter().enumerate().skip(index + 1) {
                if row.scope & other.scope != 0
                    && keys[right].contains(&vk)
                    && !(row.defaults.contains(&vk) && other.defaults.contains(&vk))
                {
                    return Err(format!("{} / {} · {}", row.id, other.id, key_name(vk, catalogue)));
                }
            }
        }
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crimsonrun_core::{library::Library, model::{EnvVar, NewGame}};

    #[cfg(windows)]
    fn fixture(folder: &Path) -> (Game, Catalogue) {
        let title = folder.join("game_scarlett_master.exe");
        fs::write(&title, b"title fixture").unwrap();
        let mut catalogue: Catalogue =
            serde_json::from_str(include_str!("../assets/crimson-controls.json")).unwrap();
        catalogue.title_sha256 = digest(&title).unwrap();

        let older_name = folder.join("Scarlett-RTX5060.exe");
        fs::write(&older_name, b"earlier library entry").unwrap();
        let mut library = Library::open(folder.join("library.json")).unwrap();
        let mut game = library.add(NewGame {
            name: "Test game".into(),
            install_dir: folder.to_path_buf(),
            executable: older_name,
            launch_args: String::new(),
        }).unwrap();
        game.env = [("CRIMSON_MNK_BINDINGS", "bindings.ini"), ("CRIMSON_MOUSE_LOOK", "1")]
            .map(|(key, value)| EnvVar { key: key.into(), value: value.into() })
            .into();
        fs::write(folder.join("bindings.ini"), "Action.Accept = F").unwrap();
        (game, catalogue)
    }

    #[test]
    #[cfg(windows)]
    fn unknown_build_shows_reference_without_reading_local_bindings() {
        let folder = tempfile::tempdir().unwrap();
        let (game, catalogue) = fixture(folder.path());
        let map = read_installation(&game, &catalogue);
        assert_eq!(map.unavailable, None);
        assert_eq!(map.source, Some("reference"));
        assert_eq!(map.config_path, None);
        assert_eq!(map.actions.len(), catalogue.actions.len() + 2);
        let accept = map.actions.iter().find(|row| row.id == "Accept").unwrap();
        assert_eq!(accept.keys, ["Enter"]);
    }

    #[test]
    #[cfg(all(windows, crimson_embedded_engine))]
    fn current_and_previous_portable_engines_show_the_local_bindings() {
        let folder = tempfile::tempdir().unwrap();
        let (game, catalogue) = fixture(folder.path());
        let engine = folder.path().join(crimson_portable::ENGINE_NAME);
        crimson_portable::install_engine(&engine).unwrap();

        let check = || {
            let map = read_installation(&game, &catalogue);
            assert_eq!(map.unavailable, None);
            assert_eq!(map.source, Some("config"));
            assert_eq!(map.config_path, Some(folder.path().join("bindings.ini")));
            assert_eq!(map.actions.len(), catalogue.actions.len() + 2);
            let accept = map.actions.iter().find(|row| row.id == "Accept").unwrap();
            assert_eq!(accept.keys, ["F"]);
        };
        check();

        if let Some(previous) = std::env::var_os("CRIMSONRUN_PREVIOUS_ENGINE_TEST") {
            fs::copy(previous, &engine).unwrap();
            assert!(!crimson_portable::is_bundled_engine(&engine));
            check();
        }
    }

    #[test]
    fn aliases_and_overrides_follow_the_installed_keyboard_grammar() {
        let data = &*CATALOGUE;
        let parsed = parse(
            "\u{feff}Action.Interact = E, 0xA4 # alternate\nAction.Character = U\nAction.ExtraAction = O\nAction.AlternateAction = N\nAction.Focus = H\nAction.TagTarget = F\nAction.EnterVehicle = E\nSensitivity=1.2",
            data,
        );
        assert!(parsed.is_err());
        let mut parsed = parse(
            "Action.Interact = E\nAction.Throttle = W\nAction.Pause = Esc, P\nSensitivity = 1",
            data,
        )
        .unwrap();
        let id = |name| data.actions.iter().position(|r| r.id == name).unwrap();
        assert_eq!(parsed.swap_remove(id("EnterVehicle")), vec![b'F']);
        assert_eq!(parse_key("0xA4", data), Some(0x12));
        assert!(parse("Action.Jump = E", data).is_err());
        assert!(parse("Action.Pause = P, P", data).is_err());
        assert_eq!(
            parse("Action.EnterVehicle = E\nAction.Interact = F\nAction.Horn = E", data).is_err(),
            true
        );
    }
}
