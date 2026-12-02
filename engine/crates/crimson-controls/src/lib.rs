//! Keyboard bindings and keycap IDs shared by Crimson and its launcher.

use std::fmt::Write;

mod keys;
pub use keys::{key_name, key_names, keycap, normalize, parse_key, pressed};

pub const FILE_NAME: &str = "controller-bindings.ini";
pub const TITLE_SHA256: &str = "e95020b2fa4a721db3df59fdecf75621730ac559d8835252f6c3b658d5a08993";

pub struct Binding {
    pub name: &'static str,
    pub label: &'static str,
    pub chinese: &'static str,
    pub controller: &'static str,
    pub icon: usize,
    defaults: &'static [u8],
}

macro_rules! inputs {
    ($($name:ident, $label:literal, $chinese:literal, $controller:literal, $icon:expr, [$($key:expr),+];)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(usize)]
        pub enum Input { $($name,)* }

        impl Input {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            pub fn binding(self) -> &'static Binding { &BINDINGS[self as usize] }

            pub fn named(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|input| input.binding().name.eq_ignore_ascii_case(name))
            }
        }

        const BINDINGS: &[Binding] = &[$(Binding {
            name: stringify!($name), label: $label, chinese: $chinese, controller: $controller,
            icon: $icon, defaults: &[$($key),+],
        },)*];
    };
}

inputs! {
    Forward, "Move forward / boat and car throttle", "向前移动／车船加速", "LS ↑", 12, [b'W'];
    Backward, "Move back / boat and car brake", "向后移动／车船刹车倒车", "LS ↓", 13, [b'S'];
    MoveLeft, "Move left / steer left", "向左移动／左转", "LS ←", 14, [b'A'];
    MoveRight, "Move right / steer right", "向右移动／右转", "LS →", 15, [b'D'];
    RT, "Fire / right trigger", "开火", "RT", 37, [1];
    LT, "Aim / left trigger", "瞄准", "LT", 35, [2];
    A, "Jump or climb / confirm", "跳跃或攀爬／确认", "A", 30, [0x10, 0x0d];
    B, "Rest or crouch / back", "休息或蹲下／返回", "B", 31, [b'R', 0x08];
    X, "Melee", "近战", "X", 32, [0x20];
    Y, "Enter or exit vehicle / interact", "上下载具／互动", "Y", 33, [b'F'];
    LB, "Weapon wheel / previous tab", "武器轮盘／上一标签", "LB", 34, [0x09];
    RB, "Cover / handbrake / next tab", "掩护／手刹／下一标签", "RB", 36, [b'Q'];
    LS, "Run / horn", "奔跑／喇叭", "LS", 16, [0x11];
    RS, "Look behind / zoom", "向后看／缩放", "RS", 25, [4];
    Menu, "Pause menu", "暂停菜单", "Menu", 38, [0x1b];
    View, "Change camera / map", "切换视角／地图", "View", 39, [b'V'];
    Up, "Navigate up", "方向上", "D ↑", 4, [0x26];
    Down, "Navigate down", "方向下", "D ↓", 5, [0x28];
    Left, "Navigate left", "方向键左", "D ←", 6, [0x25];
    Right, "Navigate right", "方向键右", "D →", 7, [0x27];

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    keys: Vec<Vec<u8>>,
}

impl Default for Profile {
    fn default() -> Self {
        Self { keys: BINDINGS.iter().map(|binding| binding.defaults.to_vec()).collect() }
    }
}

impl Profile {
    pub fn keys(&self, input: Input) -> &[u8] {
        &self.keys[input as usize]
    }

    pub fn down(&self, input: Input, down: &impl Fn(u8) -> bool) -> bool {
        self.keys(input).iter().any(|&key| pressed(key, down))
    }

    pub fn uses_key(&self, key: u8) -> bool {
        let key = normalize(key);
        self.keys.iter().any(|keys| keys.contains(&key))
    }

    pub fn icon_keys(&self, menu: bool) -> [Option<u8>; 40] {
        let mut result = [None; 40];
        for &input in Input::ALL {
            let keys = self.keys(input);
            let alternate = menu && matches!(input, Input::A | Input::B) && keys.len() == 2;
            result[input.binding().icon] = Some(keys[usize::from(alternate)]);
        }
        result
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut profile = Self::default();
        let mut seen = [false; BINDINGS.len()];
        for (index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let invalid = || format!("{FILE_NAME} · line {} · {line}", index + 1);
            let (name, value) = line.split_once('=').ok_or_else(invalid)?;
            // These four options belonged to keyboard camera steering. Do not
            // reserve their keys or discard the player's other bindings.
            if matches!(name.trim(), "Pad.LookUp" | "Pad.LookDown" | "Pad.LookLeft" | "Pad.LookRight") {
                continue;
            }
            let input = name.trim().strip_prefix("Pad.").and_then(Input::named).ok_or_else(invalid)?;
            if std::mem::replace(&mut seen[input as usize], true) {
                return Err(invalid());
            }
            profile.keys[input as usize] = value.split(',').map(|key| parse_key(key).ok_or_else(invalid)).collect::<Result<_, _>>()?;
        }
        profile.validate()?;
        Ok(profile)
    }

    pub fn assign(&mut self, input: Input, index: usize, name: Option<&str>) -> Result<(), String> {
        let mut keys = self.keys(input).to_vec();
        match name {
            Some(name) if index < 2 && index <= keys.len() => {
                let key = parse_key(name).ok_or_else(|| format!("Unsupported key · {name}"))?;
                if index == keys.len() { keys.push(key); } else { keys[index] = key; }
            }
            None if index == 1 && keys.len() == 2 => { keys.pop(); }
            _ => return Err("Invalid shortcut position.".into()),
        }
        let previous = std::mem::replace(&mut self.keys[input as usize], keys);
        if let Err(error) = self.validate() {
            self.keys[input as usize] = previous;
            return Err(error);
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), String> {
        let mut assigned: [Option<Input>; 256] = [None; 256];
        for &input in Input::ALL {
            let keys = self.keys(input);
            if !(1..=2).contains(&keys.len()) {
                return Err(format!("{} · expected one or two keys", input.binding().controller));
            }
            for &key in keys {
                if let Some(other) = assigned[usize::from(key)].replace(input) {
                    return Err(format!("{} · {} / {}", key_name(key), other.binding().controller, input.binding().controller));
                }
            }
        }
        Ok(())
    }

    pub fn to_ini(&self) -> String {
        let mut text = "# Crimson keyboard and mouse bindings. Changes are read when the game starts.\n".to_owned();
        for &input in Input::ALL {
            if self.keys(input) != input.binding().defaults {
                let keys = self.keys(input).iter().copied().map(key_name).collect::<Vec<_>>().join(", ");
                writeln!(&mut text, "Pad.{} = {keys}", input.binding().name).expect("writing to a String");
            }
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_bindings_round_trip_and_conflicts_leave_the_profile_unchanged() {
        let mut profile = Profile::default();
        let migrated = Profile::parse("Pad.LookUp=I\nPad.Y=I").unwrap();
        assert_eq!(migrated.keys(Input::Y), b"I");
        assert!(!migrated.to_ini().contains("Pad.Look"));
        assert_eq!(profile.keys(Input::A), &[0x10, 0x0d]);
        assert_eq!(profile.icon_keys(true)[30], Some(0x0d));
        assert!(profile.assign(Input::Y, 0, Some("Space")).is_err());
        assert_eq!(profile.keys(Input::Y), b"F");
        profile.assign(Input::Y, 0, Some("E")).unwrap();
        profile.assign(Input::Y, 1, Some("Mouse3")).unwrap_err();
        profile.assign(Input::A, 1, None).unwrap();
        assert_eq!(Profile::parse(&profile.to_ini()).unwrap(), profile);
        assert!(profile.down(Input::Y, &|key| key == b'E'));
        assert!(!profile.down(Input::Y, &|key| key == b'F'));
        assert_eq!(profile.icon_keys(false)[33], Some(b'E'));
    }
}
