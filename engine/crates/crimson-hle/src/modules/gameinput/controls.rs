//! GTA V PC keys routed through the selected controller scheme.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crimson_core::pc_keys::{Key, Profile};

use super::{
    A, B, DOWN, KeyState, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER,
    RIGHT_STICK, TitleKeyboardMode, TitlePadKeys, UP, VIEW, X, Y, merged,
};

#[cfg(test)]
const BACKSPACE: u8 = 0x08;
const TAB: u8 = 0x09;
#[cfg(test)]
const ENTER: u8 = 0x0d;
const LSHIFT: u8 = 0xa0;
const RSHIFT: u8 = 0xa1;
const LCTRL: u8 = 0xa2;
const RCTRL: u8 = 0xa3;
const LALT: u8 = 0xa4;
const CAPS_LOCK: u8 = 0x14;
const ESCAPE: u8 = 0x1b;
const SPACE: u8 = 0x20;
#[cfg(test)]
const PAGE_UP: u8 = 0x21;
#[cfg(test)]
const PAGE_DOWN: u8 = 0x22;
const LEFT_BRACKET: u8 = 0xdb;
const RIGHT_BRACKET: u8 = 0xdd;
const COMMA: u8 = 0xbc;
const NUMPAD4: u8 = 0x64;
const NUMPAD5: u8 = 0x65;
const NUMPAD6: u8 = 0x66;
const NUMPAD8: u8 = 0x68;
const F6: u8 = 0x75;
const F7: u8 = 0x76;
const VEHICLE: u8 = b'F';
const VEHICLE_TAP: Duration = Duration::from_millis(200);
// Absorb repeated presses during the console's enter/exit animation. As in
// VIctory-NVIDIA #482, the profile changes once per intended interaction.
const VEHICLE_REARM: Duration = Duration::from_millis(1_250);

// The original controller buttons used by the title's frontend and in-world
// panels. They must keep their physical positions across gameplay presets.
const PANEL_BUTTONS: &[(u8, Key, u32)] = &[
    (4, Key::MenuUp, UP),
    (5, Key::MenuDown, DOWN),
    (6, Key::MenuLeft, LEFT),
    (7, Key::MenuRight, RIGHT),
    (30, Key::Accept, A),
    (31, Key::Cancel, B),
    (33, Key::MenuExtra, Y),
    (34, Key::TabLeft, LEFT_SHOULDER),
    (36, Key::TabRight, RIGHT_SHOULDER),
];

const MENU_KEYS: &[(u8, u32)] = &[
    (ESCAPE, MENU),
    (b'P', MENU),
];

fn panel_key_available(profile: &Profile, mode: TitleKeyboardMode, vk: u8) -> bool {
    // A menu rebind may overlap a gameplay binding. The gameplay input keeps
    // ownership of that key while playing.
    mode == TitleKeyboardMode::Menu
        || !Key::ALL.iter().any(|&key| {
            key.binding().scope & mode.scope() != 0 && profile.keys(key).contains(&vk)
        })
}

pub fn title_panel_key(profile: &Profile, mode: TitleKeyboardMode, icon: u8) -> Option<u8> {
    let &(_, binding, _) = PANEL_BUTTONS.iter().find(|&&(id, _, _)| id == icon)?;
    profile.keys(binding).iter().copied().find(|&vk| panel_key_available(profile, mode, vk))
}

pub(super) fn panel_buttons(
    profile: &Profile, mode: TitleKeyboardMode, down: impl Fn(u8) -> bool,
) -> u32 {
    PANEL_BUTTONS.iter().fold(0, |bits, &(_, binding, button)| {
        if profile.down(binding, |vk| {
            down(vk) && panel_key_available(profile, mode, crimson_core::pc_keys::normalize(vk))
        }) {
            bits | button
        } else {
            bits
        }
    })
}

const COMMON: &[(u8, u32)] = &[
    (b'C', RIGHT_STICK),
    (b'Z', DOWN),
    (TAB, LEFT_SHOULDER),
    (LALT, RIGHT),
];

const FOOT: &[(u8, u32)] = &[
    (LSHIFT, LEFT_STICK),
    (RSHIFT, LEFT_STICK),
    (SPACE, A),
    (LCTRL, B),
    (RCTRL, B),
    (CAPS_LOCK, LEFT_STICK | RIGHT_STICK),
    (b'E', Y),
    (b'Q', RIGHT_SHOULDER),
    (b'R', X),
    (b'G', RIGHT),
    (COMMA, LEFT),
];

const DRIVE: &[(u8, u32)] = &[
    (SPACE, A),
    (b'E', LEFT_STICK),
    (b'H', B),
    (b'X', B),
    (b'R', X),
    (b'Q', LEFT),
];

const FLIGHT: &[(u8, u32)] = &[
    (b'A', X),
    (b'D', B),
    (b'G', LEFT_STICK),
    (SPACE, RIGHT_SHOULDER),
    (b'Q', LEFT),
    (COMMA, LEFT),
];

const SWIM: &[(u8, u32)] = &[
    (LSHIFT, LEFT_STICK),
    (RSHIFT, LEFT_STICK),
    (COMMA, LEFT),
    (b'R', X),
];
const PARACHUTE: &[(u8, u32)] = &[(COMMA, LEFT)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    Default,
    Classic,
    LeftHanded,
}

impl Preset {
    pub(super) fn from_title(index: u32) -> Self {
        match index {
            1 => Self::Classic,
            2 => Self::LeftHanded,
            _ => Self::Default,
        }
    }

    fn trigger_keys_before_routing(self, mode: TitleKeyboardMode) -> Option<[Key; 2]> {
        use Key::*;
        use TitleKeyboardMode::*;
        Some(match mode {
            Menu => return None,
            Walk | Swim | Passenger => [Aim, Attack],
            Drive | Fly => [Brake, Throttle],
            Bicycle if self == Self::Classic => [Brake, CycleFrontBrake],
            Bicycle => [Brake, Throttle],
            Parachute => [ParachuteLeft, ParachuteRight],
        })
    }

    /// PC actions that feed the original controller's physical LT and RT.
    pub fn trigger_keys(self, mode: TitleKeyboardMode) -> Option<[Key; 2]> {
        let mut keys = self.trigger_keys_before_routing(mode)?;
        if self == Self::LeftHanded {
            keys.swap(0, 1);
        }
        Some(keys)
    }

    fn route(self, mode: Mode, pad: &mut PadState) {
        let original = pad.buttons;
        match (self, mode) {
            (Self::Classic, Mode::Foot) => {
                let faces = original & !(A | B | X | LEFT_STICK);
                pad.buttons = faces
                    | button_as(original, A, X)
                    | button_as(original, X, B)
                    | button_as(original, B, LEFT_STICK)
                    | button_as(original, LEFT_STICK, A);
            }
            (Self::Classic | Self::LeftHanded, Mode::Drive) => {
                pad.buttons =
                    (original & !(B | X)) | button_as(original, B, X) | button_as(original, X, B);
            }
            _ => {}
        }
        if self == Self::LeftHanded {
            let buttons = pad.buttons;
            let mirrored = LEFT_SHOULDER | RIGHT_SHOULDER | LEFT_STICK | RIGHT_STICK;
            pad.buttons = (buttons & !mirrored)
                | button_as(buttons, LEFT_SHOULDER, RIGHT_SHOULDER)
                | button_as(buttons, RIGHT_SHOULDER, LEFT_SHOULDER)
                | button_as(buttons, LEFT_STICK, RIGHT_STICK)
                | button_as(buttons, RIGHT_STICK, LEFT_STICK);
            std::mem::swap(&mut pad.left_trigger, &mut pad.right_trigger);
            std::mem::swap(&mut pad.left_x, &mut pad.right_x);
            std::mem::swap(&mut pad.left_y, &mut pad.right_y);
        }
    }
}

fn button_as(buttons: u32, from: u32, to: u32) -> u32 {
    if buttons & from == 0 { 0 } else { to }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Foot,
    Menu,
    Drive,
    Flight,
}

impl Mode {
    #[cfg(windows)]
    pub(super) fn caption(self) -> &'static str {
        match self {
            Self::Foot => "键鼠 步行",
            Self::Menu => "键鼠 菜单",
            Self::Drive => "键鼠 驾驶",
            Self::Flight => "键鼠 飞行",
        }
    }

    #[cfg(windows)]
    pub(super) fn hints(self) -> &'static [&'static str] {
        match self {
            Self::Menu => &["[ENTER] SELECT  [BACKSPACE] BACK  [PGUP/PGDN] TABS"],
            Self::Foot => &[
                "[WASD] MOVE  [SPACE] JUMP  [F] ENTER",
                "[LMB] FIRE  [RMB] AIM  [ALT] PARTNER",
            ],
            Self::Drive => &[
                "[W] GAS  [S] BRAKE  [A/D] STEER",
                "[Q] RADIO  [LEFT/RIGHT] SIGNALS  [F] EXIT",
            ],
            Self::Flight => &[
                "[W] [S] THROTTLE  [F] EXIT",
                "[NUM 4/6] ROLL  [NUM 8/5] PITCH",
            ],
        }
    }
}

#[derive(Default)]
pub(super) struct Pointer {
    pub(super) captured: bool,
    pub(super) stick: [f32; 2],
    pub(super) buttons: [bool; 3],
    pub(super) wheel: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WheelContext {
    Loadout,
    Scope,
}

#[derive(Default)]
struct Wheel {
    context: Option<WheelContext>,
    pending: i32,
    active: Option<(Instant, bool)>,
}

impl Wheel {
    fn sample(&mut self, context: Option<WheelContext>, delta: i32, now: Instant) -> PadState {
        if self.context != context {
            *self = Self {
                context,
                ..Default::default()
            };
        }
        let Some(context) = context else {
            return PadState::default();
        };
        // Win32 devices may report fractional detents. Keep the remainder
        // and emit a distinct press and release for each complete detent.
        const DETENT: i32 = 120;
        const PRESS: Duration = Duration::from_millis(75);
        const PERIOD: Duration = Duration::from_millis(115);
        self.pending = self
            .pending
            .saturating_add(delta)
            .clamp(-8 * DETENT, 8 * DETENT);
        if self
            .active
            .is_none_or(|(start, _)| now.saturating_duration_since(start) >= PERIOD)
        {
            self.active = (self.pending.abs() >= DETENT).then(|| {
                let forward = self.pending > 0;
                self.pending -= self.pending.signum() * DETENT;
                (now, forward)
            });
        }
        let Some((_, forward)) = self
            .active
            .filter(|(start, _)| now.saturating_duration_since(*start) < PRESS)
        else {
            return PadState::default();
        };
        match context {
            WheelContext::Loadout => PadState {
                left_trigger: f32::from(u8::from(forward)),
                right_trigger: f32::from(u8::from(!forward)),
                ..Default::default()
            },
            WheelContext::Scope => PadState {
                buttons: if forward { UP } else { DOWN },
                ..Default::default()
            },
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    pub(super) mode: Mode,
    pub(super) preset: Preset,
    pub(super) view_camera: bool,
    pub(super) title_mode: Option<TitleKeyboardMode>,
    pub(super) title_keys: TitlePadKeys,
    pub(super) title_signals: Option<[bool; 256]>,
    mode_keys: [bool; 3],
    vehicle_press: Option<Instant>,
    vehicle_read: Option<Arc<AtomicBool>>,
    vehicle_held: bool,
    wheel: Wheel,
}

impl Controls {
    pub(super) fn vehicle_read(&self) -> Option<Arc<AtomicBool>> {
        self.vehicle_read.clone()
    }

    pub(super) fn cancel_vehicle_input(&mut self) {
        self.vehicle_read = None;
        self.vehicle_held = false;
    }

    pub(super) fn cancel_input(&mut self) {
        self.cancel_vehicle_input();
        self.wheel = Wheel::default();
    }

    pub(super) fn sample(
        &mut self,
        keys: &[KeyState],
        pointer: &Pointer,
        now: Instant,
    ) -> PadState {
        let title_signals = self.title_signals;
        let held = |vk: u8| match &title_signals {
            Some(inputs) => inputs[vk as usize],
            None => match vk {
                1 => pointer.buttons[0],
                2 => pointer.buttons[1],
                4 => pointer.buttons[2],
                _ => keys.iter().any(|key| key.virtual_key == vk),
            },
        };
        let [left, right, middle] = [held(1), held(2), held(4)];
        let strength = |vk| f32::from(u8::from(held(vk)));
        let axis = |positive, negative| strength(positive) - strength(negative);
        let native = self.title_mode.is_some();
        // The supported title routes E and F as distinct game actions.
        // The stock Y pulse belongs to compatibility mode.
        let vehicle = !native && held(VEHICLE);
        let [drive, flight] = [held(F6), held(F7)];
        let [was_drive, was_flight, was_vehicle] =
            std::mem::replace(&mut self.mode_keys, [drive, flight, vehicle]);
        if let Some(mode) = self.title_mode {
            let next = match mode {
                TitleKeyboardMode::Menu => Mode::Menu,
                TitleKeyboardMode::Drive | TitleKeyboardMode::Bicycle => Mode::Drive,
                TitleKeyboardMode::Fly => Mode::Flight,
                _ => Mode::Foot,
            };
            if self.mode != next {
                self.cancel_input();
                self.mode = next;
            }
        }
        if self.mode == Mode::Menu {
            // Use the game's original frontend buttons. No movement, fire,
            // interact or vehicle inputs are sent while the frontend is open.
            let buttons = MENU_KEYS
                .iter()
                .chain(&[(b'R', X), (b'C', RIGHT_STICK), (b'M', VIEW), (LSHIFT, LEFT_STICK)])
                .filter(|(key, _)| held(*key))
                .fold(0, |bits, (_, button)| bits | button);
            let axis = |pos, neg| if title_signals.is_some() { axis(pos, neg) } else { 0.0 };
            return PadState {
                buttons: buttons | self.title_keys.panel_buttons,
                left_x: axis(b'D', b'A'),
                left_y: axis(b'W', b'S'),
                right_x: axis(b'L', b'J'),
                right_y: axis(b'I', b'K'),
                ..Default::default()
            };
        }
        let since_vehicle = self
            .vehicle_press
            .map(|start| now.saturating_duration_since(start));
        let drive_edge = !native && drive && !was_drive;
        let flight_edge = !native && flight && !was_flight;
        let manual_mode = drive_edge || flight_edge;
        let vehicle_edge = vehicle
            && !was_vehicle
            && !manual_mode
            && since_vehicle.is_none_or(|elapsed| elapsed >= VEHICLE_REARM);
        if vehicle_edge {
            self.vehicle_press = Some(now);
            self.vehicle_read = Some(Arc::new(AtomicBool::new(false)));
            self.vehicle_held = !native;
        } else if !vehicle || manual_mode {
            self.vehicle_held = false;
        }
        if manual_mode {
            // A manual correction applies immediately, including to a key
            // already held, while the repeat guard still protects the title.
            self.cancel_vehicle_input();
        }

        if flight_edge {
            self.mode = if self.mode == Mode::Flight {
                Mode::Foot
            } else {
                Mode::Flight
            };
        } else if drive_edge {
            self.mode = if self.mode == Mode::Drive {
                Mode::Foot
            } else {
                Mode::Drive
            };
        } else if !native && vehicle_edge {
            // F sends enter/exit and changes the local layout. F6/F7 can
            // correct it after scripted seating or a missed entry.
            self.mode = if self.mode == Mode::Foot {
                Mode::Drive
            } else {
                Mode::Foot
            };
        }
        let mut pad = PadState {
            buttons: COMMON
                .iter()
                .filter(|(key, _)| {
                    held(*key)
                        && !(native
                            && (*key == LALT || (*key == b'C' && right && self.mode == Mode::Foot)))
                })
                .fold(0, |bits, (_, bit)| bits | bit),
            right_x: axis(b'L', b'J'),
            right_y: axis(b'I', b'K'),
            ..Default::default()
        };
        if held(if self.view_camera { b'V' } else { b'M' }) {
            pad.buttons |= VIEW;
        }
        let trigger_mode = self.title_mode.unwrap_or(match self.mode {
            Mode::Menu => TitleKeyboardMode::Menu,
            Mode::Foot => TitleKeyboardMode::Walk,
            Mode::Drive => TitleKeyboardMode::Drive,
            Mode::Flight => TitleKeyboardMode::Fly,
        });
        if let Some(keys) = self.preset.trigger_keys_before_routing(trigger_mode) {
            [pad.left_trigger, pad.right_trigger] =
                keys.map(|key| key.signal().map_or(0.0, &strength));
        }
        let swim_up = self.title_mode == Some(TitleKeyboardMode::Swim)
            && held(b'S')
            && (held(LSHIFT) || held(RSHIFT));
        let (buttons, context) = match self.mode {
            Mode::Menu => unreachable!(),
            Mode::Foot => {
                if self.title_mode != Some(TitleKeyboardMode::Passenger) {
                    pad.left_x = axis(b'D', b'A');
                    pad.left_y = if swim_up {
                        strength(b'W')
                    } else {
                        axis(b'W', b'S')
                    };
                }
                if right && held(b'T') {
                    pad.buttons |= Y;
                }
                let scope =
                    right && matches!(self.title_mode, None | Some(TitleKeyboardMode::Walk));
                if scope {
                    if middle {
                        pad.buttons |= RIGHT_STICK;
                    }
                    if native && held(0x25) {
                        pad.buttons |= LEFT;
                    }
                    if held(LEFT_BRACKET) {
                        pad.buttons |= DOWN;
                    }
                    if held(RIGHT_BRACKET) {
                        pad.buttons |= UP;
                    }
                }
                let buttons = match self.title_mode {
                    Some(TitleKeyboardMode::Swim) => {
                        if held(SPACE) {
                            pad.buttons |= RIGHT_SHOULDER;
                        }
                        if swim_up {
                            pad.buttons |= A;
                        }
                        SWIM
                    }
                    Some(TitleKeyboardMode::Parachute) => {
                        if left {
                            pad.buttons |= RIGHT_SHOULDER;
                        }
                        PARACHUTE
                    }
                    Some(TitleKeyboardMode::Walk) => {
                        if self.title_keys.jump {
                            pad.buttons |= A;
                        }
                        if self.title_keys.cover {
                            pad.buttons |= RIGHT_SHOULDER;
                        }
                        FOOT
                    }
                    _ => FOOT,
                };
                (buttons, scope.then_some(WheelContext::Scope))
            }
            Mode::Drive => {
                pad.left_x = axis(b'D', b'A');
                if self.title_mode == Some(TitleKeyboardMode::Bicycle) {
                    if self.preset == Preset::Classic && held(b'W') {
                        pad.buttons |= A;
                    }
                    if held(CAPS_LOCK) {
                        pad.buttons |= if self.preset == Preset::LeftHanded {
                            LEFT_STICK
                        } else {
                            A
                        };
                    }
                    if held(b'E') {
                        pad.buttons |= if self.preset == Preset::LeftHanded {
                            A
                        } else {
                            LEFT_STICK
                        };
                    }
                    if held(SPACE) {
                        pad.buttons |= B;
                    }
                } else if native {
                    if self.title_keys.lights {
                        pad.buttons |= B;
                    }
                    if held(0x25) {
                        pad.buttons |= LEFT;
                    }
                    if held(0x27) {
                        pad.buttons |= RIGHT;
                    }
                }
                (DRIVE, None)
            }
            Mode::Flight => {
                pad.left_x = axis(NUMPAD6, NUMPAD4);
                pad.left_y = axis(NUMPAD8, NUMPAD5);
                (FLIGHT, None)
            }
        };
        let native_action = |key| match key {
            SPACE => matches!(
                self.title_mode,
                Some(
                    TitleKeyboardMode::Walk
                        | TitleKeyboardMode::Passenger
                        | TitleKeyboardMode::Bicycle
                )
            ),
            b'E' => self.mode == Mode::Foot || self.title_mode == Some(TitleKeyboardMode::Bicycle),
            CAPS_LOCK | b'X' | b'Q' => true,
            b'H' => true,
            b'G' => self.mode != Mode::Flight,
            b'A' | b'D' => self.mode == Mode::Flight && held(b'A') && held(b'D'),
            LSHIFT | RSHIFT => swim_up,
            _ => false,
        };
        pad.buttons |= buttons
            .iter()
            .filter(|(key, _)| held(*key) && !(native && native_action(*key)))
            .fold(0, |bits, (_, bit)| bits | bit);
        if self.title_keys.radio
            && matches!(
                self.title_mode,
                Some(
                    TitleKeyboardMode::Walk
                        | TitleKeyboardMode::Drive
                        | TitleKeyboardMode::Fly
                        | TitleKeyboardMode::Swim
                )
            )
        {
            pad.buttons |= LEFT;
        }
        if (left && self.mode == Mode::Drive) || (right && self.mode == Mode::Flight) {
            pad.buttons |= RIGHT_SHOULDER;
        }
        let context = if !pointer.captured {
            None
        } else if self.mode == Mode::Foot && held(TAB) {
            Some(WheelContext::Loadout)
        } else {
            context
        };
        // A dial press in the loadout is consumed as an inventory command
        // instead of sharing the trigger with a held accelerator.
        let wheel = self.wheel.sample(context, pointer.wheel, now);
        if context == Some(WheelContext::Loadout) {
            pad.left_trigger = wheel.left_trigger;
            pad.right_trigger = wheel.right_trigger;
        }
        // Marvisak/VIctory #2230 (desplmfao): keep a short tap available
        // until the title reads it. Scope this to the synthetic vehicle
        // button and cap a pending tap at the existing repeat interval.
        // While it is pending, neither layout sends throttle or fire.
        if self.vehicle_press.is_some_and(|start| {
            let elapsed = now.saturating_duration_since(start);
            elapsed >= VEHICLE_REARM
                || (elapsed >= VEHICLE_TAP
                    && self
                        .vehicle_read
                        .as_ref()
                        .is_some_and(|read| read.load(Ordering::Relaxed)))
        }) {
            self.vehicle_read = None;
        }
        if self.vehicle_read.is_some() || self.vehicle_held {
            pad.buttons |= Y;
            pad.left_trigger = 0.0;
            pad.right_trigger = 0.0;
        }
        let mut pad = merged(
            pad,
            PadState {
                buttons: wheel.buttons,
                right_x: pointer.stick[0],
                right_y: pointer.stick[1],
                ..Default::default()
            },
        );
        self.preset.route(self.mode, &mut pad);
        // Physical panel buttons are added after routing the gameplay preset.
        pad.buttons |= MENU_KEYS
            .iter()
            .filter(|(key, _)| held(*key))
            .fold(0, |bits, (_, button)| bits | button);
        if native {
            pad.buttons |= self.title_keys.panel_buttons;
            if held(0x26) {
                pad.buttons |= UP;
            }
        } else {
            pad.buttons |= PANEL_BUTTONS
                .iter()
                .filter(|(_, key, _)| key.signal().is_some_and(&held))
                .fold(0, |bits, (_, _, button)| bits | button);
        }
        pad
    }
}

// Reverse the actual keyboard sampler for original button artwork. A key
// that directly sends one physical button is suitable for a generic prompt.
// Dedicated panel keys take priority when several keys send that button.
pub fn physical_prompt_keys(
    profile: &Profile, mode: TitleKeyboardMode, preset: Preset, view_camera: bool,
) -> [Option<u8>; 40] {
    const BUTTON_ICONS: &[(usize, u32)] = &[
        (16, LEFT_STICK), (25, RIGHT_STICK), (32, X), (38, MENU), (39, VIEW),
    ];
    let mut result = [None; 40];
    for &(icon, _, _) in PANEL_BUTTONS {
        result[usize::from(icon)] = title_panel_key(profile, mode, icon);
    }
    if let Some([lt, rt]) = preset.trigger_keys(mode) {
        result[35] = profile.keys(lt).first().copied();
        result[37] = profile.keys(rt).first().copied();
    }
    let now = Instant::now();
    let mut tried = [false; 256];
    for &action in Key::ALL.iter().filter(|key| key.binding().scope & mode.scope() != 0) {
        for &vk in profile.keys(action) {
            if std::mem::replace(&mut tried[usize::from(vk)], true) {
                continue;
            }
            let down = |key| key == vk;
            let mut controls = Controls {
                title_mode: Some(mode),
                preset,
                view_camera,
                title_signals: Some(profile.signals(mode.scope(), down)),
                title_keys: TitlePadKeys::read(profile, mode, down, down),
                ..Controls::default()
            };
            let pad = controls.sample(&[], &Pointer::default(), now);
            for &(icon, button) in BUTTON_ICONS {
                if pad.buttons == button {
                    result[icon].get_or_insert(vk);
                }
            }
            for &(icon, _, button) in PANEL_BUTTONS {
                if pad.buttons == button {
                    result[usize::from(icon)].get_or_insert(vk);
                }
            }
            for (icon, value) in [
                (12, pad.left_y), (13, -pad.left_y), (14, -pad.left_x), (15, pad.left_x),
                (21, pad.right_y), (22, -pad.right_y), (23, -pad.right_x), (24, pad.right_x),
            ] {
                if value > 0.0 {
                    result[icon].get_or_insert(vk);
                }
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(virtual_keys: &[u8]) -> Vec<KeyState> {
        virtual_keys
            .iter()
            .map(|&virtual_key| KeyState {
                virtual_key,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn gta5_foot_keys_match_the_titles_default_scheme() {
        let now = Instant::now();
        let mut controls = Controls::default();
        let key = |key| controls_for_key(key, now);
        assert_eq!(key(LSHIFT).buttons, LEFT_STICK);
        assert_eq!(key(SPACE).buttons, A);
        assert_eq!(key(RCTRL).buttons, B);
        assert_eq!(key(b'E').buttons, Y);
        assert_eq!(key(b'F').buttons, Y);
        assert_eq!(key(b'Q').buttons, RIGHT_SHOULDER);
        assert_eq!(key(TAB).buttons, LEFT_SHOULDER);
        assert_eq!(key(b'M').buttons, VIEW);
        assert_eq!(key(b'G').buttons, RIGHT);
        let pad = controls.sample(
            &keys(b"WD"),
            &Pointer {
                captured: true,
                stick: [0.5, -0.25],
                buttons: [true, true, false],
                wheel: 0,
            },
            now,
        );
        assert_eq!(
            (pad.left_x, pad.left_y, pad.right_x, pad.right_y),
            (1.0, 1.0, 0.5, -0.25)
        );
        assert_eq!((pad.left_trigger, pad.right_trigger), (1.0, 1.0));
    }

    #[test]
    fn gta5_pc_actions_reach_the_slot_for_each_preset() {
        let now = Instant::now();
        let pointer = Pointer::default();
        for (preset, sprint, jump, crouch, melee, cover, horn, light) in [
            (
                Preset::Default,
                LEFT_STICK,
                A,
                B,
                X,
                RIGHT_SHOULDER,
                LEFT_STICK,
                B,
            ),
            (
                Preset::Classic,
                A,
                X,
                LEFT_STICK,
                B,
                RIGHT_SHOULDER,
                LEFT_STICK,
                X,
            ),
            (
                Preset::LeftHanded,
                RIGHT_STICK,
                A,
                B,
                X,
                LEFT_SHOULDER,
                RIGHT_STICK,
                X,
            ),
        ] {
            let mut controls = Controls {
                preset,
                ..Default::default()
            };
            for (key, button) in [
                (LSHIFT, sprint),
                (SPACE, jump),
                (LCTRL, crouch),
                (b'R', melee),
                (b'Q', cover),
                (ENTER, A),
                (BACKSPACE, B),
                (PAGE_UP, LEFT_SHOULDER),
                (PAGE_DOWN, RIGHT_SHOULDER),
            ] {
                assert_eq!(
                    controls.sample(&keys(&[key]), &pointer, now).buttons,
                    button
                );
            }
            let aim_and_move = controls.sample(
                &keys(b"W"),
                &Pointer {
                    captured: true,
                    stick: [0.25, 0.0],
                    buttons: [false, true, false],
                    ..Default::default()
                },
                now,
            );
            if preset == Preset::LeftHanded {
                assert_eq!(
                    (
                        aim_and_move.right_trigger,
                        aim_and_move.right_y,
                        aim_and_move.left_x
                    ),
                    (1.0, 1.0, 0.25)
                );
            } else {
                assert_eq!(
                    (
                        aim_and_move.left_trigger,
                        aim_and_move.left_y,
                        aim_and_move.right_x
                    ),
                    (1.0, 1.0, 0.25)
                );
            }
            controls.mode = Mode::Drive;
            for (key, button) in [(b'E', horn), (b'H', light), (b'X', light), (SPACE, A)] {
                assert_eq!(
                    controls.sample(&keys(&[key]), &pointer, now).buttons,
                    button
                );
            }
            controls.mode = Mode::Flight;
            let flight =
                controls.sample(&keys(&[b'W', b'A', NUMPAD6, NUMPAD8, b'G']), &pointer, now);
            assert_eq!(flight.buttons, X | horn);
            if preset == Preset::LeftHanded {
                assert_eq!(
                    (flight.left_trigger, flight.right_x, flight.right_y),
                    (1.0, 1.0, 1.0)
                );
            } else {
                assert_eq!(
                    (flight.right_trigger, flight.left_x, flight.left_y),
                    (1.0, 1.0, 1.0)
                );
            }
        }
    }

    #[test]
    fn title_keyboard_routes_shared_keys_and_axes_under_all_three_presets() {
        let now = Instant::now();
        let pointer = Pointer::default();
        for (preset, run, crouch, loadout) in [
            (Preset::Default, LEFT_STICK, B, LEFT_SHOULDER),
            (Preset::Classic, A, LEFT_STICK, LEFT_SHOULDER),
            (Preset::LeftHanded, RIGHT_STICK, B, RIGHT_SHOULDER),
        ] {
            let mut controls = Controls {
                title_mode: Some(TitleKeyboardMode::Walk),
                preset,
                ..Default::default()
            };
            for (key, button) in [
                (LSHIFT, run),
                (RSHIFT, run),
                (LCTRL, crouch),
                (RCTRL, crouch),
                (TAB, loadout),
                (b'Z', DOWN),
                (COMMA, LEFT),
                (b'M', VIEW),
                (ESCAPE, MENU),
                (0x26, UP),
            ] {
                assert_eq!(
                    controls.sample(&keys(&[key]), &pointer, now).buttons,
                    button
                );
            }
            assert_eq!(controls.sample(&keys(b"F"), &pointer, now).buttons, 0);
            assert_eq!(controls.sample(&keys(&[LALT]), &pointer, now).buttons, 0);
            controls.view_camera = true;
            assert_eq!(controls.sample(&keys(b"V"), &pointer, now).buttons, VIEW);
            assert_eq!(controls.sample(&keys(b"M"), &pointer, now).buttons, 0);

            for mode in [
                TitleKeyboardMode::Walk,
                TitleKeyboardMode::Swim,
                TitleKeyboardMode::Parachute,
            ] {
                controls.title_mode = Some(mode);
                let pad = controls.sample(&keys(b"WA"), &pointer, now);
                let directed = if preset == Preset::LeftHanded {
                    (pad.right_x, pad.right_y)
                } else {
                    (pad.left_x, pad.left_y)
                };
                assert_eq!(directed, (-1.0, 1.0));
            }
            controls.title_mode = Some(TitleKeyboardMode::Drive);
            let pad = controls.sample(&keys(b"WD"), &pointer, now);
            if preset == Preset::LeftHanded {
                assert_eq!(
                    (pad.right_x, pad.left_trigger, pad.right_trigger),
                    (1.0, 1.0, 0.0)
                );
            } else {
                assert_eq!(
                    (pad.left_x, pad.left_trigger, pad.right_trigger),
                    (1.0, 0.0, 1.0)
                );
            }
            controls.title_mode = Some(TitleKeyboardMode::Fly);
            let pad = controls.sample(&keys(&[NUMPAD4, NUMPAD5, b'S', COMMA, b'G']), &pointer, now);
            assert_eq!(
                pad.buttons,
                LEFT | if preset == Preset::LeftHanded {
                    RIGHT_STICK
                } else {
                    LEFT_STICK
                }
            );
            if preset == Preset::LeftHanded {
                assert_eq!(
                    (pad.right_x, pad.right_y, pad.right_trigger),
                    (-1.0, -1.0, 1.0)
                );
            } else {
                assert_eq!(
                    (pad.left_x, pad.left_y, pad.left_trigger),
                    (-1.0, -1.0, 1.0)
                );
            }
        }
    }

    #[test]
    fn title_swim_ascent_parachute_fire_and_bicycle_pedals_do_not_leak_other_actions() {
        let now = Instant::now();
        let pointer = Pointer {
            captured: true,
            buttons: [true, false, false],
            ..Default::default()
        };
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            let mut controls = Controls {
                preset,
                title_mode: Some(TitleKeyboardMode::Swim),
                ..Default::default()
            };
            let pad = controls.sample(&keys(&[b'S', LSHIFT]), &Pointer::default(), now);
            let ascent = if preset == Preset::Classic { X } else { A };
            assert_eq!((pad.buttons, pad.left_y, pad.right_y), (ascent, 0.0, 0.0));
            controls.title_mode = Some(TitleKeyboardMode::Parachute);
            let pad = controls.sample(&keys(&[b'Q', COMMA]), &pointer, now);
            let (fire, left_brake, right_brake) = if preset == Preset::LeftHanded {
                (LEFT_SHOULDER, 0.0, 1.0)
            } else {
                (RIGHT_SHOULDER, 1.0, 0.0)
            };
            assert_eq!(
                (pad.buttons, pad.left_trigger, pad.right_trigger),
                (LEFT | fire, left_brake, right_brake)
            );
            controls.title_mode = Some(TitleKeyboardMode::Bicycle);
            let pedal = controls.sample(&keys(b"W"), &Pointer::default(), now);
            let brake = controls.sample(&keys(b"S"), &Pointer::default(), now);
            match preset {
                Preset::Default => {
                    assert_eq!((pedal.right_trigger, brake.left_trigger), (1.0, 1.0))
                }
                Preset::Classic => assert_eq!(
                    (pedal.buttons, brake.left_trigger, brake.right_trigger),
                    (A, 1.0, 0.0)
                ),
                Preset::LeftHanded => {
                    assert_eq!((pedal.left_trigger, brake.right_trigger), (1.0, 1.0))
                }
            }
        }
    }

    #[test]
    fn native_lights_and_bicycle_jump_avoid_the_melee_slot_in_each_preset() {
        let now = Instant::now();
        let pointer = Pointer::default();
        for (preset, face, melee) in [
            (Preset::Default, B, X),
            (Preset::Classic, X, B),
            (Preset::LeftHanded, X, B),
        ] {
            let mut controls = Controls {
                preset,
                title_mode: Some(TitleKeyboardMode::Drive),
                title_keys: TitlePadKeys { lights: true, ..Default::default() },
                ..Default::default()
            };
            assert_eq!(controls.sample(&keys(b"H"), &pointer, now).buttons, face);
            controls.title_keys.lights = false;
            assert_eq!(controls.sample(&keys(b"R"), &pointer, now).buttons, melee);
            controls.title_mode = Some(TitleKeyboardMode::Bicycle);
            assert_eq!(controls.sample(&keys(&[SPACE]), &pointer, now).buttons, face);
            assert_eq!(controls.sample(&keys(b"R"), &pointer, now).buttons, melee);
        }
    }

    #[test]
    fn remapped_boat_throttle_keeps_steering_and_each_presets_trigger() {
        use crimson_core::pc_keys::{self, Profile};

        let profile = Profile::parse("Action.Throttle=N").unwrap();
        let now = Instant::now();
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            let mut controls = Controls {
                preset,
                title_mode: Some(TitleKeyboardMode::Drive),
                title_signals: Some(profile.signals(pc_keys::DRIVE, |key| b"ND".contains(&key))),
                ..Default::default()
            };
            let pad = controls.sample(&keys(b"ND"), &Pointer::default(), now);
            if preset == Preset::LeftHanded {
                assert_eq!((pad.left_trigger, pad.right_trigger, pad.right_x), (1.0, 0.0, 1.0));
            } else {
                assert_eq!((pad.left_trigger, pad.right_trigger, pad.left_x), (0.0, 1.0, 1.0));
            }
            controls.title_signals = Some(profile.signals(pc_keys::DRIVE, |key| key == b'W'));
            let old = controls.sample(&keys(b"W"), &Pointer::default(), now);
            assert_eq!((old.left_trigger, old.right_trigger), (0.0, 0.0));
        }
    }

    #[test]
    fn contextual_controls_ignore_legacy_mode_keys() {
        let now = Instant::now();
        let pointer = Pointer::default();
        for (title_mode, expected_mode) in [
            (TitleKeyboardMode::Walk, Mode::Foot),
            (TitleKeyboardMode::Drive, Mode::Drive),
            (TitleKeyboardMode::Fly, Mode::Flight),
        ] {
            let mut controls = Controls {
                title_mode: Some(title_mode),
                ..Default::default()
            };
            for pressed in [[F6], [F7]] {
                assert_eq!(
                    controls.sample(&keys(&pressed), &pointer, now),
                    PadState::default()
                );
                assert_eq!(controls.mode, expected_mode);
            }
        }
    }

    #[test]
    fn menu_buttons_are_invariant_and_gameplay_inputs_stop_in_menus() {
        let now = Instant::now();
        let pointer = Pointer {
            captured: true,
            stick: [0.5, 0.5],
            buttons: [true, true, false],
            wheel: 120,
        };
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            let mut controls = Controls {
                preset,
                title_mode: Some(TitleKeyboardMode::Menu),
                ..Default::default()
            };
            for (key, button) in [
                (PAGE_UP, LEFT_SHOULDER),
                (PAGE_DOWN, RIGHT_SHOULDER),
                (ENTER, A),
                (BACKSPACE, B),
                (ESCAPE, MENU),
                (0x25, LEFT),
                (0x26, UP),
                (0x27, RIGHT),
                (0x28, DOWN),
                (b'R', X),
                (b'C', RIGHT_STICK),
                (b'Y', Y),
            ] {
                controls.title_keys = TitlePadKeys::read(
                    &Profile::default(), TitleKeyboardMode::Menu, |vk| vk == key, |vk| vk == key,
                );
                assert_eq!(
                    controls.sample(&keys(&[key]), &pointer, now),
                    PadState {
                        buttons: button,
                        ..Default::default()
                    }
                );
            }
            controls.title_keys = TitlePadKeys::default();
            assert_eq!(
                controls.sample(&keys(b"WSADFE "), &pointer, now),
                PadState::default()
            );

            controls.title_mode = Some(TitleKeyboardMode::Passenger);
            assert_eq!(
                controls.sample(&keys(b"WSAD"), &Pointer::default(), now),
                PadState::default()
            );
        }
    }

    #[test]
    fn the_world_panel_keys_emit_original_buttons_in_all_three_presets() {
        let profile = Profile::default();
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            for mode in [TitleKeyboardMode::Walk, TitleKeyboardMode::Menu, TitleKeyboardMode::Drive] {
                for (icon, key, button) in [
                    (30, ENTER, A),
                    (31, BACKSPACE, B),
                    (33, b'Y', Y),
                    (34, PAGE_UP, LEFT_SHOULDER),
                    (36, PAGE_DOWN, RIGHT_SHOULDER),
                ] {
                    let down = |vk| vk == key;
                    let mut controls = Controls {
                        preset,
                        title_mode: Some(mode),
                        title_signals: Some(profile.play_signals(mode.scope(), |_| false, down)),
                        title_keys: TitlePadKeys::read(&profile, mode, down, down),
                        ..Default::default()
                    };
                    assert_eq!(title_panel_key(&profile, mode, icon), Some(key));
                    let pad = controls.sample(&[], &Pointer::default(), Instant::now());
                    assert_eq!(pad, PadState { buttons: button, ..Default::default() }, "{mode:?} {preset:?} {key:#x}");
                }
            }
        }
    }

    #[test]
    fn a_panel_rebind_cannot_also_trigger_a_playing_key() {
        let profile = Profile::parse("Action.Accept = F").unwrap();
        assert_eq!(title_panel_key(&profile, TitleKeyboardMode::Menu, 30), Some(b'F'));
        assert_eq!(title_panel_key(&profile, TitleKeyboardMode::Walk, 30), None);
        assert_eq!(panel_buttons(&profile, TitleKeyboardMode::Walk, |vk| vk == b'F'), 0);
        assert_eq!(panel_buttons(&profile, TitleKeyboardMode::Menu, |vk| vk == b'F'), A);
        assert_eq!(physical_prompt_keys(&profile, TitleKeyboardMode::Walk, Preset::Default, false)[30], Some(SPACE));
    }

    #[test]
    fn tap_and_hold_release_times_follow_the_keyboard() {
        let start = Instant::now();
        let pointer = Pointer::default();
        for (mode, key, button) in [
            (Mode::Foot, b'Z', DOWN),
            (Mode::Foot, LALT, RIGHT),
            (Mode::Foot, LCTRL, B),
            (Mode::Foot, 0x26, UP),
            (Mode::Foot, TAB, LEFT_SHOULDER),
            (Mode::Drive, b'Q', LEFT),
            (Mode::Drive, b'X', B),
            (Mode::Flight, b'Q', LEFT),
        ] {
            let mut controls = Controls {
                mode,
                ..Controls::default()
            };
            let input = keys(&[key]);
            let mut sample = |keys, ms| {
                controls
                    .sample(keys, &pointer, start + Duration::from_millis(ms))
                    .buttons
            };
            assert_eq!(sample(&input, 0), button);
            assert_eq!(sample(&[], 100), 0);
            assert_eq!(sample(&input, 200), button);
            assert_eq!(sample(&input, 3000), button);
            assert_eq!(sample(&[], 3001), 0);
        }
    }

    #[test]
    fn signals_paging_and_aimed_weapon_swap_use_separate_keys() {
        let now = Instant::now();
        let pointer = Pointer::default();
        let mut drive = Controls {
            mode: Mode::Drive,
            ..Controls::default()
        };
        assert_eq!(drive.sample(&keys(&[0x25]), &pointer, now).buttons, LEFT);
        assert_eq!(drive.sample(&keys(&[0x27]), &pointer, now).buttons, RIGHT);
        assert_eq!(
            drive
                .sample(&keys(&[LEFT_BRACKET, RIGHT_BRACKET]), &pointer, now)
                .buttons,
            0
        );
        assert_eq!(
            drive
                .sample(&keys(&[PAGE_UP, PAGE_DOWN]), &pointer, now)
                .buttons,
            LEFT_SHOULDER | RIGHT_SHOULDER,
        );
        let mut foot = Controls::default();
        assert_eq!(foot.sample(&keys(b"T"), &pointer, now).buttons, 0);
        let aim = Pointer {
            captured: true,
            buttons: [false, true, false],
            ..Pointer::default()
        };
        assert_eq!(foot.sample(&keys(b"T"), &aim, now).buttons, Y);
        assert_eq!(foot.sample(&keys(&[LEFT_BRACKET]), &aim, now).buttons, DOWN);
        assert_eq!(foot.sample(&keys(&[RIGHT_BRACKET]), &aim, now).buttons, UP);
        let precision = Pointer {
            captured: true,
            buttons: [false, true, true],
            ..Pointer::default()
        };
        assert_eq!(foot.sample(&[], &precision, now).buttons, RIGHT_STICK);
        assert_eq!(drive.sample(&[], &aim, now).buttons, 0);
        let mut flight = Controls {
            mode: Mode::Flight,
            ..Controls::default()
        };
        assert_eq!(flight.sample(&[], &aim, now).buttons, RIGHT_SHOULDER);
    }

    #[test]
    fn held_context_shortcuts_release_on_focus_or_mode_change() {
        let start = Instant::now();
        let letter = keys(&[LALT]);
        let mouse = Pointer::default();
        let mut controls = Controls::default();
        assert_eq!(controls.sample(&letter, &mouse, start).buttons, RIGHT);
        let changed = start + Duration::from_millis(1);
        assert_eq!(controls.sample(&keys(&[F6]), &mouse, changed).buttons, 0);
        assert_eq!(controls.mode, Mode::Drive);
        assert_eq!(controls.sample(&keys(b"Q"), &mouse, changed).buttons, LEFT);
        controls.cancel_input();
        assert_eq!(controls.sample(&[], &mouse, changed).buttons, 0);
    }

    fn controls_for_key(key: u8, now: Instant) -> PadState {
        Controls::default().sample(&keys(&[key]), &Pointer::default(), now)
    }

    #[test]
    fn mode_keys_are_edge_triggered_and_w_only_accelerates_in_a_vehicle() {
        let now = Instant::now();
        let mut controls = Controls::default();
        let pointer = Pointer::default();
        let pad = controls.sample(&keys(&[F6, b'W', b'A', SPACE, b'E']), &pointer, now);
        assert_eq!(controls.mode, Mode::Drive);
        assert_eq!(pad.buttons, A | LEFT_STICK);
        assert_eq!(
            (pad.left_x, pad.left_y, pad.left_trigger, pad.right_trigger),
            (-1.0, 0.0, 0.0, 1.0)
        );
        controls.sample(&keys(&[F6]), &pointer, now);
        assert_eq!(controls.mode, Mode::Drive);

        let pad = controls.sample(
            &keys(&[F7, b'S', b'D', NUMPAD4, NUMPAD8, b'G']),
            &pointer,
            now,
        );
        assert_eq!(controls.mode, Mode::Flight);
        assert_eq!(pad.buttons, B | LEFT_STICK);
        assert_eq!(
            (pad.left_x, pad.left_y, pad.left_trigger, pad.right_trigger),
            (-1.0, 1.0, 1.0, 0.0)
        );
        controls.sample(&[], &pointer, now);
        let pad = controls.sample(&keys(&[F7, b'W']), &pointer, now);
        assert_eq!(controls.mode, Mode::Foot);
        assert_eq!((pad.left_y, pad.right_trigger), (1.0, 0.0));
    }

    #[test]
    fn f_follows_enter_exit_and_only_ws_supply_vehicle_triggers() {
        let start = Instant::now();
        let mut controls = Controls::default();
        let mouse = Pointer {
            captured: true,
            buttons: [true, true, false],
            wheel: -120,
            ..Default::default()
        };
        let tap = controls.sample(&keys(b"FW"), &mouse, start);
        assert_eq!(controls.mode, Mode::Drive);
        assert_ne!(tap.buttons & Y, 0);
        assert_eq!((tap.left_trigger, tap.right_trigger), (0.0, 0.0));
        controls
            .vehicle_read()
            .unwrap()
            .store(true, Ordering::Relaxed);

        controls.sample(&[], &mouse, start + Duration::from_millis(25));
        let early = controls.sample(&keys(b"F"), &mouse, start + Duration::from_millis(50));
        assert_eq!(
            controls.mode,
            Mode::Drive,
            "a second tap inside the same pulse"
        );
        assert_ne!(early.buttons & Y, 0);
        let ready = start + VEHICLE_TAP;
        let mouse_only = controls.sample(&keys(&[TAB]), &mouse, ready);
        assert_eq!(
            (mouse_only.left_trigger, mouse_only.right_trigger),
            (0.0, 0.0)
        );
        assert_ne!(mouse_only.buttons & RIGHT_SHOULDER, 0);
        assert_eq!(mouse_only.buttons & Y, 0);

        let throttle = controls.sample(&keys(&[TAB, b'W']), &mouse, ready);
        assert_eq!((throttle.left_trigger, throttle.right_trigger), (0.0, 1.0));
        let reverse = controls.sample(&keys(b"S"), &mouse, ready);
        assert_eq!((reverse.left_trigger, reverse.right_trigger), (1.0, 0.0));

        let repeat = start + Duration::from_millis(500);
        let held_repeat = controls.sample(&keys(b"FW"), &mouse, repeat);
        assert_eq!(controls.mode, Mode::Drive);
        assert_eq!(held_repeat.buttons & Y, 0);
        assert_eq!(held_repeat.right_trigger, 1.0);
        let late_hold = controls.sample(&keys(b"F"), &mouse, start + VEHICLE_REARM);
        assert_eq!(late_hold.buttons & Y, 0);
        controls.sample(&[], &mouse, start + VEHICLE_REARM);

        let exit_at = start + VEHICLE_REARM;
        let exit = controls.sample(&keys(b"F"), &mouse, exit_at);
        assert_eq!(controls.mode, Mode::Foot);
        assert_ne!(exit.buttons & Y, 0);
        assert_eq!((exit.left_trigger, exit.right_trigger), (0.0, 0.0));
        controls
            .vehicle_read()
            .unwrap()
            .store(true, Ordering::Relaxed);
        let walk = controls.sample(&keys(b"W"), &Pointer::default(), exit_at + VEHICLE_TAP);
        assert_eq!((walk.left_y, walk.right_trigger), (1.0, 0.0));
    }

    #[test]
    fn a_short_vehicle_press_survives_a_slow_read_but_expires_if_unread() {
        let mut controls = Controls::default();
        let start = Instant::now();
        let pointer = Pointer::default();

        controls.sample(&keys(b"F"), &pointer, start);
        let read = controls.vehicle_read().unwrap();
        let later = start + Duration::from_millis(650);
        let delayed = controls.sample(&keys(b"W"), &pointer, later);
        assert_ne!(delayed.buttons & Y, 0);
        assert_eq!(delayed.right_trigger, 0.0);
        read.store(true, Ordering::Relaxed);

        let after_read = controls.sample(&keys(b"W"), &pointer, later);
        assert_eq!(after_read.buttons & Y, 0);
        assert_eq!(after_read.right_trigger, 1.0);

        let another = start + VEHICLE_REARM;
        controls.sample(&keys(b"F"), &pointer, another);
        let released = controls.sample(&[], &pointer, another + VEHICLE_REARM);
        assert_eq!(released.buttons & Y, 0);
        assert!(controls.vehicle_read().is_none());
    }

    #[test]
    fn an_accepted_f_can_be_held_without_switching_twice() {
        let start = Instant::now();
        let mut controls = Controls::default();
        let pointer = Pointer::default();
        controls.sample(&keys(b"F"), &pointer, start);
        let held = controls.sample(&keys(b"F"), &pointer, start + VEHICLE_REARM);
        assert_eq!(controls.mode, Mode::Drive);
        assert_ne!(held.buttons & Y, 0);
        let released = controls.sample(&[], &pointer, start + VEHICLE_REARM);
        assert_eq!(released.buttons & Y, 0);
    }

    #[test]
    fn correcting_a_scripted_seat_stops_the_old_pulse_without_sending_y() {
        let start = Instant::now();
        let mut controls = Controls {
            mode: Mode::Drive,
            ..Default::default()
        };
        let pointer = Pointer {
            captured: true,
            buttons: [true, false, false],
            ..Default::default()
        };
        controls.sample(&keys(b"F"), &pointer, start);
        assert_eq!(controls.mode, Mode::Foot);
        let corrected = controls.sample(
            &keys(&[F6, b'S']),
            &pointer,
            start + Duration::from_millis(100),
        );
        assert_eq!(controls.mode, Mode::Drive);
        assert_eq!(corrected.buttons & Y, 0);
        assert_eq!(
            (corrected.left_trigger, corrected.right_trigger),
            (1.0, 0.0)
        );

        let interact = controls.sample(&keys(b"Y"), &Pointer::default(), start + VEHICLE_TAP);
        assert_ne!(interact.buttons & Y, 0);
        assert_eq!(controls.mode, Mode::Drive);
    }

    #[test]
    fn wheel_detents_release_between_presses_and_clear_when_capture_ends() {
        let start = Instant::now();
        let mut controls = Controls::default();
        let mut pointer = Pointer {
            captured: true,
            wheel: -240,
            ..Default::default()
        };
        let tab = keys(&[TAB]);
        let first = controls.sample(&tab, &pointer, start);
        assert_eq!((first.buttons, first.right_trigger), (LEFT_SHOULDER, 1.0));
        pointer.wheel = 0;
        assert_eq!(
            controls
                .sample(&tab, &pointer, start + Duration::from_millis(90))
                .right_trigger,
            0.0
        );
        assert_eq!(
            controls
                .sample(&tab, &pointer, start + Duration::from_millis(120))
                .right_trigger,
            1.0
        );
        assert_eq!(
            controls
                .sample(
                    &tab,
                    &Pointer::default(),
                    start + Duration::from_millis(130)
                )
                .right_trigger,
            0.0
        );

        pointer.buttons[1] = true;
        pointer.wheel = 120;
        let scope = controls.sample(&[], &pointer, start + Duration::from_millis(140));
        assert_eq!((scope.buttons, scope.left_trigger), (UP, 1.0));
    }
}
