//! Physical keyboard bindings shared by GameInput, the F1 editor and prompt rendering.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};

use anyhow::{Context, Result, bail, ensure};

pub const WALK: u8 = 1;
pub const DRIVE: u8 = 2;
pub const FLIGHT: u8 = 4;
pub const BIKE: u8 = 8;
pub const SWIM: u8 = 16;
pub const CHUTE: u8 = 32;
pub const PASSENGER: u8 = 64;
pub const MENU: u8 = 128;
const PLAY: u8 = WALK | DRIVE | FLIGHT | BIKE | SWIM | CHUTE | PASSENGER;
const GROUND: u8 = WALK | SWIM | CHUTE;
const VEHICLES: u8 = DRIVE | FLIGHT | BIKE;
const ALL: u8 = PLAY | MENU;

pub struct Binding {
    pub name: &'static str,
    pub label: &'static str,
    pub scope: u8,
    defaults: &'static [u8],
    /// Stable internal input used by the controller routing. None is a
    /// title action, timed gesture, or action composed from other bindings.
    signal: Option<u8>,
}

macro_rules! actions {
    ($($name:ident, $label:literal, $scope:expr, [$($key:expr),+], $signal:expr;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(usize)]
        pub enum Key { $($name,)* }

        impl Key {
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            pub fn binding(self) -> &'static Binding { &BINDINGS[self as usize] }

            /// The stable controller route used after physical keys are resolved.
            pub fn signal(self) -> Option<u8> { self.binding().signal }
        }

        static BINDINGS: &[Binding] = &[$(Binding {
            name: stringify!($name), label: $label, scope: $scope,
            defaults: &[$($key),+], signal: $signal,
        },)*];
    };
}

actions! {
    Forward, "向前移动", GROUND | MENU, [b'W'], Some(b'W');
    Backward, "向后移动", GROUND | MENU, [b'S'], Some(b'S');
    Left, "向左移动", GROUND | MENU, [b'A'], Some(b'A');
    Right, "向右移动", GROUND | MENU, [b'D'], Some(b'D');
    Sprint, "奔跑／加速游泳", WALK | SWIM, [0x10], Some(0xa0);
    Jump, "跳跃／攀爬／近战闪避", WALK, [0x20], None;
    Crouch, "蹲下／休息", WALK, [0x11], Some(0xa2);
    CoverRadio, "短按掩护／长按电台或载具菜单", WALK | DRIVE | FLIGHT | SWIM, [b'Q'], None;
    Attack, "开火／抓扯", WALK | DRIVE | BIKE | SWIM | CHUTE | PASSENGER, [1], Some(1);
    Aim, "瞄准／锁定", WALK | DRIVE | BIKE | SWIM | PASSENGER, [2], Some(2);
    Melee, "近战／换弹", WALK | DRIVE | BIKE | SWIM | PASSENGER, [b'R'], Some(b'R');
    Interact, "场景互动／拾取", WALK, [b'E'], None;
    EnterVehicle, "上下载具／脱离降落伞", PLAY, [b'F'], None;
    Grenade, "引爆／瞄准时快投", WALK, [b'G'], None;
    WeaponWheel, "短按收枪／长按武器轮盘", PLAY, [9], Some(9);
    PrecisionAim, "精确瞄准", WALK, [4], Some(4);
    Shoulder, "瞄准时换肩", WALK, [0x25], Some(0x25);
    QuickSwap, "瞄准时快换武器", WALK, [b'T'], Some(b'T');
    ZoomIn, "瞄准镜备用放大", WALK, [0xdd], Some(0xdd);
    ZoomOut, "瞄准镜备用缩小", WALK, [0xdb], Some(0xdb);
    Radar, "目标／小地图／快捷导航", PLAY, [b'Z'], Some(b'Z');
    Character, "搭档／切换角色", PLAY, [0x12], None;
    Map, "打开地图", PLAY, [b'M'], Some(b'M');
    Camera, "切换镜头距离", PLAY, [b'V'], Some(b'V');
    LookBehind, "向后看", PLAY, [b'C'], Some(b'C');
    LookUp, "键盘视角向上", ALL, [b'I'], Some(b'I');
    LookDown, "键盘视角向下", ALL, [b'K'], Some(b'K');
    LookLeft, "键盘视角向左", ALL, [b'J'], Some(b'J');
    LookRight, "键盘视角向右", ALL, [b'L'], Some(b'L');
    Phone, "手机／扫描／车内互动", PLAY, [0x26], Some(0x26);
    RadioToggle, "切换电台／收音机", WALK | FLIGHT | SWIM | CHUTE, [0xbc], Some(0xbc);
    Throttle, "车船加速／飞机增油门／蹬车", VEHICLES, [b'W'], Some(b'W');
    Brake, "车船刹车倒车／飞机减油门／自行车后刹", VEHICLES, [b'S'], Some(b'S');
    SteerLeft, "载具左转／飞机左偏航", VEHICLES, [b'A'], Some(b'A');
    SteerRight, "载具右转／飞机右偏航", VEHICLES, [b'D'], Some(b'D');
    Horn, "喇叭／氮气／自行车铃", DRIVE | BIKE, [b'E'], Some(b'E');
    Handbrake, "手刹", DRIVE, [0x20], Some(0x20);
    Headlights, "车灯", DRIVE, [b'H'], None;
    VehicleDuck, "载具内压低身体", DRIVE, [b'X'], None;
    SignalLeft, "左转向灯", DRIVE, [0x25], Some(0x25);
    SignalRight, "右转向灯", DRIVE, [0x27], Some(0x27);
    FlightAttack, "飞行载具开火", FLIGHT, [2, 0x20], Some(2);
    LandingGear, "起落架", FLIGHT, [b'G'], Some(b'G');
    RollLeft, "飞机左横滚", FLIGHT, [0x64], Some(0x64);
    RollRight, "飞机右横滚", FLIGHT, [0x66], Some(0x66);
    PitchDown, "飞机压低机头", FLIGHT, [0x68], Some(0x68);
    PitchUp, "飞机抬起机头", FLIGHT, [0x65], Some(0x65);
    CycleSprint, "自行车加速骑行", BIKE, [0x14], Some(0x14);
    CycleJump, "自行车跳车身", BIKE, [0x20], Some(0x20);
    CycleFrontBrake, "自行车前刹（经典方案）", BIKE, [b'Q'], Some(b'Q');
    Dive, "游泳下潜", SWIM, [0x20], Some(0x20);
    ParachuteLeft, "左刹伞", CHUTE, [b'Q'], Some(b'Q');
    ParachuteRight, "右刹伞", CHUTE, [b'E'], Some(b'E');
    Pause, "暂停／继续", ALL, [0x1b, b'P'], Some(0x1b);
    Accept, "菜单确认／选账户", MENU, [13], Some(13);
    Cancel, "菜单返回／取消", MENU, [8], Some(8);
    TabLeft, "菜单上一标签", MENU, [0x21], Some(0x21);
    TabRight, "菜单下一标签", MENU, [0x22], Some(0x22);
    MenuUp, "菜单向上", MENU, [0x26], Some(0x26);
    MenuDown, "菜单向下", MENU, [0x28], Some(0x28);
    MenuLeft, "菜单向左", MENU, [0x25], Some(0x25);
    MenuRight, "菜单向右", MENU, [0x27], Some(0x27);
    MenuOption, "菜单选项／还原设置", MENU, [b'R'], Some(b'R');
    MenuExtra, "菜单额外选项／全部还原", MENU, [b'Y'], Some(b'Y');
    MenuPreview, "预览暂停／继续", MENU, [b'C'], Some(b'C');
    MenuSelect, "菜单视图键", MENU, [b'M'], Some(b'M');
    MenuStick, "菜单左摇杆按下", MENU, [0x10], Some(0xa0);
    DeleteItem, "菜单删除选中项", MENU, [0x2e], None;
    Cinematic, "电影镜头", PLAY, [b'B'], None;
    Focus, "聚焦镜头", WALK, [b'N'], None;
    ExtraAction, "场景额外操作／使用特殊能力", PLAY, [b'U'], None;
    AlternateAction, "场景替代操作", PLAY, [b'O'], None;
    TagTarget, "标记目标", WALK, [b'H'], None;
    Discard, "丢弃物品", WALK, [b'X'], None;
}

#[derive(Clone)]
pub struct Profile {
    keys: Vec<Vec<u8>>,
    pub sensitivity: f32,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            keys: BINDINGS.iter().map(|row| row.defaults.to_vec()).collect(),
            sensitivity: 1.0,
        }
    }
}

pub fn normalize(vk: u8) -> u8 {
    match vk {
        0xa0 | 0xa1 => 0x10,
        0xa2 | 0xa3 => 0x11,
        0xa4 | 0xa5 => 0x12,
        _ => vk,
    }
}

const SPECIAL: &[(u8, &str, u8)] = &[
    (1, "Mouse1", 37),
    (2, "Mouse2", 35),
    (4, "Mouse3", 68),
    (8, "Backspace", 31),
    (9, "Tab", 60),
    (13, "Enter", 30),
    (0x10, "Shift", 59),
    (0x11, "Ctrl", 16),
    (0x12, "Alt", 63),
    (0x14, "CapsLock", 65),
    (0x1b, "Esc", 38),
    (0x20, "Space", 58),
    (0x21, "PgUp", 34),
    (0x22, "PgDn", 36),
    (0x25, "Left", 6),
    (0x26, "Up", 4),
    (0x27, "Right", 7),
    (0x28, "Down", 5),
    (0x2e, "Delete", 89),
    (0x64, "Num4", 85),
    (0x65, "Num5", 86),
    (0x66, "Num6", 87),
    (0x68, "Num8", 88),
    (0xbc, "Comma", 67),
    (0xdb, "LeftBracket", 83),
    (0xdd, "RightBracket", 84),
];
const LETTER_GLYPHS: [u8; 26] = [
    14, 74, 25, 15, 23, 24, 27, 28, 77, 78, 79, 80, 39, 75, 81, 82, 61, 32, 13, 29, 76, 66, 12, 64,
    33, 62,
];

pub fn keycap(vk: u8) -> Option<u8> {
    let vk = normalize(vk);
    if vk.is_ascii_uppercase() {
        return Some(LETTER_GLYPHS[(vk - b'A') as usize]);
    }
    SPECIAL
        .iter()
        .find_map(|&(key, _, glyph)| (vk == key).then_some(glyph))
}

pub fn key_name(vk: u8) -> String {
    let vk = normalize(vk);
    if vk.is_ascii_uppercase() {
        return (vk as char).to_string();
    }
    SPECIAL
        .iter()
        .find(|row| row.0 == vk)
        .map_or_else(|| format!("0x{vk:02X}"), |row| row.1.to_owned())
}

// Named virtual keys and the backwards-compatible hex syntax follow
// ItsMK1/VIctory-MnK-patches, 727b8195 (GPL-3.0).
pub fn parse_key(text: &str) -> Option<u8> {
    let text = text.trim().to_ascii_uppercase();
    let vk = match text.as_bytes() {
        [byte] if byte.is_ascii_uppercase() => *byte,
        _ => {
            if let Some(hex) = text.strip_prefix("0X") {
                normalize(u8::from_str_radix(hex, 16).ok()?)
            } else {
                SPECIAL
                    .iter()
                    .find(|row| row.1.eq_ignore_ascii_case(&text))?
                    .0
            }
        }
    };
    keycap(vk).map(|_| vk)
}

fn pressed(key: u8, down: &impl Fn(u8) -> bool) -> bool {
    down(key)
        || match key {
            0x10 => down(0xa0) || down(0xa1),
            0x11 => down(0xa2) || down(0xa3),
            0x12 => down(0xa4) || down(0xa5),
            _ => false,
        }
}

impl Profile {
    pub fn keys(&self, action: Key) -> &[u8] {
        &self.keys[action as usize]
    }

    pub fn cap(&self, action: Key) -> u8 {
        keycap(self.keys(action)[0]).expect("validated keycap")
    }

    pub fn is_default(&self, action: Key) -> bool {
        self.keys(action) == action.binding().defaults
    }

    pub fn down(&self, action: Key, down: impl Fn(u8) -> bool) -> bool {
        self.keys(action).iter().any(|&key| pressed(key, &down))
    }

    /// Resolve a device read once. The internal controller routes remain
    /// stable when a user changes physical keys.
    pub fn signals(&self, scope: u8, down: impl Fn(u8) -> bool) -> [bool; 256] {
        self.play_signals(scope, &down, &down)
    }

    pub fn play_signals(
        &self,
        scope: u8,
        held: impl Fn(u8) -> bool,
        pressed: impl Fn(u8) -> bool,
    ) -> [bool; 256] {
        let mut result = [false; 256];
        for &action in Key::ALL {
            let row = action.binding();
            if row.scope & scope != 0
                && let Some(vk) = row.signal
            {
                let pulse = matches!(
                    action,
                    Key::Map
                        | Key::Camera
                        | Key::Radar
                        | Key::Pause
                        | Key::Phone
                        | Key::Accept
                        | Key::Cancel
                        | Key::TabLeft
                        | Key::TabRight
                        | Key::MenuUp
                        | Key::MenuDown
                        | Key::MenuLeft
                        | Key::MenuRight
                        | Key::MenuOption
                        | Key::MenuExtra
                        | Key::MenuPreview
                        | Key::MenuSelect
                        | Key::LandingGear
                        | Key::SignalLeft
                        | Key::SignalRight
                        | Key::CycleJump
                        | Key::WeaponWheel
                        | Key::Melee
                        | Key::QuickSwap
                        | Key::Horn
                );
                result[vk as usize] |= if pulse {
                    self.down(action, &pressed)
                } else {
                    self.down(action, &held)
                };
            }
        }
        result
    }

    fn check(&self, action: Key) -> Result<()> {
        let row = action.binding();
        let keys = self.keys(action);
        for (at, &vk) in keys.iter().enumerate() {
            ensure!(
                !keys[..at].contains(&vk),
                "{}重复绑定了 {}",
                row.label,
                key_name(vk)
            );
            for &other in Key::ALL {
                let rhs = other.binding();
                if other != action
                    && row.scope & rhs.scope != 0
                    && self.keys(other).contains(&vk)
                    && !(row.defaults.contains(&vk) && rhs.defaults.contains(&vk))
                {
                    bail!("{} 与 {} 都使用 {}", row.label, rhs.label, key_name(vk));
                }
            }
        }
        Ok(())
    }

    pub fn rebind(&mut self, action: Key, vk: u8) -> Result<()> {
        let vk = normalize(vk);
        ensure!(keycap(vk).is_some(), "这个键没有可用的游戏键帽");
        let old = std::mem::replace(&mut self.keys[action as usize], vec![vk]);
        if let Err(error) = self.check(action) {
            self.keys[action as usize] = old;
            return Err(error);
        }
        Ok(())
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut profile = Profile::default();
        for (line_number, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default().trim();
            if line.is_empty() {
                continue;
            }
            let invalid = || anyhow::anyhow!("第 {} 行无法读取（{line}）", line_number + 1);
            let (name, value) = line.split_once('=').ok_or_else(invalid)?;
            let name = name.trim();
            if name.eq_ignore_ascii_case("Sensitivity") {
                profile.sensitivity = value
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .ok_or_else(invalid)?;
                continue;
            }
            let (prefix, name) = name.split_once('.').ok_or_else(invalid)?;
            ensure!(prefix.eq_ignore_ascii_case("Action"), "{}", invalid());
            let action = Key::ALL
                .iter()
                .copied()
                .find(|action| action.binding().name.eq_ignore_ascii_case(name))
                .ok_or_else(invalid)?;
            profile.keys[action as usize] = value
                .split(',')
                .map(|value| parse_key(value).ok_or_else(invalid))
                .collect::<Result<Vec<_>>>()?;
        }
        for &action in Key::ALL {
            profile.check(action)?;
        }
        Ok(profile)
    }

    fn to_ini(&self) -> String {
        let mut text = format!(
            "# Crimson keyboard controls. F1 opens the editor.\n# Comma-separated alternate keys are accepted. The first is shown in the game.\nSensitivity = {}\n",
            self.sensitivity,
        );
        for &action in Key::ALL {
            if !self.is_default(action) {
                use std::fmt::Write;
                let keys = self
                    .keys(action)
                    .iter()
                    .copied()
                    .map(key_name)
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(text, "Action.{} = {}", action.binding().name, keys);
            }
        }
        text
    }
}

static PROFILE: LazyLock<RwLock<Arc<Profile>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Profile::default())));
static PATH: OnceLock<PathBuf> = OnceLock::new();
static ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn current() -> Arc<Profile> {
    Arc::clone(&PROFILE.read().unwrap_or_else(|e| e.into_inner()))
}

pub fn editable() -> bool {
    PATH.get().is_some()
}

pub fn error() -> Option<String> {
    ERROR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn load(title_dir: &Path) -> Result<()> {
    let path = std::env::var_os("CRIMSON_MNK_BINDINGS")
        .filter(|p| !p.is_empty())
        .map_or_else(|| title_dir.join("bindings.ini"), PathBuf::from);
    let result = match std::fs::read_to_string(&path) {
        Ok(text) => Profile::parse(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Profile::default()),
        Err(error) => Err(error.into()),
    }
    .with_context(|| format!("读取 {}", path.display()));
    let _ = PATH.set(path);
    match result {
        Ok(profile) => {
            *PROFILE.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(profile);
            Ok(())
        }
        Err(error) => {
            *ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{error:#}"));
            Err(error)
        }
    }
}

pub fn save(profile: Profile) -> Result<()> {
    let path = PATH.get().context("未加载键盘配置路径")?;
    let mut active = PROFILE.write().unwrap_or_else(|e| e.into_inner());
    let temp = path.with_extension(format!("ini.{}.tmp", std::process::id()));
    std::fs::write(&temp, profile.to_ini()).with_context(|| format!("写入 {}", temp.display()))?;
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(error).with_context(|| format!("保存 {}", path.display()));
    }
    *active = Arc::new(profile);
    *ERROR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_ini_and_custom_keys_drive_the_same_glyph_and_vehicle_signal() {
        let profile = Profile::parse(
            "Action.Interact = U\nAction.EnterVehicle = F\nAction.Throttle = J\nSensitivity = 1.15\n",
        );
        assert!(profile.is_err()); // J still turns the camera.
        let profile = Profile::parse(
            "Action.Interact = E\nAction.EnterVehicle = F\nAction.Throttle = N\nSensitivity = 1.15\n",
        ).unwrap();
        assert!(profile.signals(DRIVE, |vk| vk == b'N')[b'W' as usize]);
        assert!(!profile.signals(DRIVE, |vk| vk == b'W')[b'W' as usize]);
        assert!(profile.signals(WALK, |vk| vk == b'W')[b'W' as usize]);
        assert_eq!(profile.cap(Key::Throttle), 75);
        assert_eq!(
            Profile::parse(&profile.to_ini())
                .unwrap()
                .cap(Key::Throttle),
            75
        );
        assert!(profile.down(Key::Sprint, |vk| vk == 0xa1));
    }

    #[test]
    fn short_menu_presses_survive_until_the_title_update_without_extending_throttle() {
        let profile = Profile::default();
        let menu = profile.play_signals(MENU, |_| false, |vk| vk == 13);
        assert!(menu[13]);
        let boat = profile.play_signals(DRIVE, |_| false, |vk| vk == b'W');
        assert!(!boat[b'W' as usize]);
    }

    #[test]
    fn allows_disjoint_contexts_and_rejects_actual_conflicts_atomically() {
        let mut profile = Profile::default();
        assert!(
            profile
                .rebind(Key::VehicleDuck, b'E')
                .unwrap_err()
                .to_string()
                .contains("喇叭")
        );
        assert_eq!(profile.cap(Key::VehicleDuck), 64);
        profile.rebind(Key::Accept, b'F').unwrap();
        assert!(profile.signals(MENU, |vk| vk == b'F')[13]);
        assert!(!profile.signals(WALK, |vk| vk == b'F')[13]);
    }
}
