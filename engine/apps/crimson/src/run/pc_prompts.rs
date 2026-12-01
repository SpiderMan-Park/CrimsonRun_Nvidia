use std::cell::{Cell, RefCell};
use std::collections::HashMap;
#[cfg(feature = "diagnostics")]
use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::sync::{Arc, LazyLock};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crimson_hle::modules::gameinput::{
    self, TitleControlPreset as Preset, TitleKeyboardMode as Mode,
};
use crimson_loader::callhook::{Regs, after_stub, hook_entry, redirect_call};

use super::pc_actions::view_camera;
use super::pc_bindings::{self, Key};

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static PARSED: AtomicUsize = AtomicUsize::new(0);
#[cfg(feature = "diagnostics")]
static SEEN: LazyLock<Mutex<HashSet<(u32, u32, u8, usize, Glyph)>>> = LazyLock::new(Mutex::default);
static MOUSE_LOOK: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("CRIMSON_MOUSE_LOOK").is_none_or(|value| value != "0"));
#[cfg(feature = "diagnostics")]
static TRACE: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("CRIMSON_PROMPT_PROBE").is_some_and(|value| value == "1"));
/// The native parser carries up to six button symbols. Keep the original
/// hold style and use a sequence only when there are several physical keys.
const PROMPT_KEYS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Glyph {
    caps: [u8; PROMPT_KEYS],
    len: u8,
}

impl Glyph {
    const fn one(cap: u8) -> Self {
        Self {
            caps: [cap, 0, 0, 0, 0, 0],
            len: 1,
        }
    }

    fn as_slice(&self) -> &[u8] {
        &self.caps[..usize::from(self.len)]
    }

    fn extend(&mut self, caps: &[u8]) -> Option<()> {
        let start = usize::from(self.len);
        let end = start + caps.len();
        self.caps.get_mut(start..end)?.copy_from_slice(caps);
        self.len = end as u8;
        Some(())
    }

    fn keys(profile: &Profile, actions: &[Key], artwork: Option<u8>) -> Self {
        if let Some(cap) = artwork
            && actions.iter().all(|&action| profile.is_default(action))
        {
            return Self::one(cap);
        }
        let mut glyph = Self {
            caps: [0; PROMPT_KEYS],
            len: actions.len() as u8,
        };
        for (cap, &action) in glyph.caps.iter_mut().zip(actions) {
            *cap = profile.cap(action);
        }
        glyph
    }

    fn alternatives(profile: &Profile, action: Key) -> Self {
        let mut glyph = Self {
            caps: [0; PROMPT_KEYS],
            len: 0,
        };
        for (at, &vk) in profile.keys(action).iter().take(PROMPT_KEYS).enumerate() {
            glyph.caps[at] = crimson_core::pc_keys::keycap(vk).expect("profile has art");
            glyph.len += 1;
        }
        glyph
    }
}

use crimson_core::pc_keys::Profile;

fn token(glyph: Glyph, hold: usize) -> *const i8 {
    use std::fmt::Write;
    static TOKENS: LazyLock<Mutex<HashMap<(Glyph, usize), CString>>> =
        LazyLock::new(Mutex::default);
    let mut tokens = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    // A CString's allocation is stable even if the HashMap grows. The
    // title copies the string after the hook returns.
    tokens
        .entry((glyph, hold))
        .or_insert_with(|| {
            let mut label = String::from("~INPUT_33|PromptId=CrimsonKey");
            for cap in glyph.as_slice() {
                let _ = write!(label, "{cap:02}");
            }
            if hold != 0 {
                label.push_str(",PromptStyle=1");
            }
            label.push('~');
            CString::new(label).unwrap()
        })
        .as_ptr()
}

const SLOTS: [u8; 18] = [
    39, 38, 35, 37, 34, 36, 4, 5, 6, 7, 33, 30, 32, 31, 17, 16, 26, 25,
];

#[derive(Default)]
struct Preview {
    provider: usize,
    scheme: u32,
    context: u32,
    camera: bool,
    rows: [[u32; 2]; 18],
    rendered_rows: [[Option<Glyph>; 2]; 18],
}

impl Preview {
    fn action(&self, row: usize, hold: usize) -> u32 {
        let [primary, alternate] = self.rows[row];
        match (hold, primary, alternate) {
            (0, 0, value) | (1, value, 0) => value,
            (0, value, _) | (1, _, value) => value,
            _ => 0,
        }
    }

    fn key(&self, row: usize, hold: usize) -> Option<Glyph> {
        glyph(self.action(row, hold), self.context, self.camera)
    }
}

#[derive(Clone, Copy)]
struct IconOverride {
    resume: u64,
    output: *mut u32,
    mapping: IconMapping,
}

#[derive(Clone, Copy)]
enum IconMapping {
    Explicit(Glyph),
    Action(Glyph),
    Physical,
}

struct PhysicalKeys {
    profile: Arc<Profile>,
    mode: Mode,
    preset: Preset,
    camera: bool,
    keys: [Option<u8>; 40],
}

static PREVIEW: LazyLock<Mutex<Preview>> = LazyLock::new(Mutex::default);

thread_local! {
    static ROW: Cell<Option<usize>> = const { Cell::new(None) };
    static ICON_PARSE: Cell<Option<IconOverride>> = const { Cell::new(None) };
    static PHYSICAL_KEYS: RefCell<Option<PhysicalKeys>> = const { RefCell::new(None) };
}

fn with_physical_keys<R>(use_keys: impl FnOnce(&PhysicalKeys) -> R) -> R {
    let (mode, preset, camera) = gameinput::title_keyboard_context();
    let profile = pc_bindings::current();
    PHYSICAL_KEYS.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|known| {
            !Arc::ptr_eq(&known.profile, &profile)
                || (known.mode, known.preset, known.camera) != (mode, preset, camera)
        }) {
            let keys = gameinput::physical_prompt_keys(&profile, mode, preset, camera);
            *cached = Some(PhysicalKeys { profile, mode, preset, camera, keys });
        }
        use_keys(cached.as_ref().expect("cached physical keys"))
    })
}

const fn title_hash(name: &str) -> u32 {
    let bytes = name.as_bytes();
    let mut hash = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        hash = hash.wrapping_add(bytes[i].to_ascii_lowercase() as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
        i += 1;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash.wrapping_add(hash << 15)
}

const MOVE: &[Key] = &[Key::Forward, Key::Left, Key::Backward, Key::Right];
const STEER: &[Key] = &[Key::SteerLeft, Key::SteerRight];
const FLIGHT: &[Key] = &[Key::PitchDown, Key::RollLeft, Key::PitchUp, Key::RollRight];
const MENU: &[Key] = &[Key::MenuUp, Key::MenuLeft, Key::MenuDown, Key::MenuRight];

fn glyph(action: u32, context: u32, camera: bool) -> Option<Glyph> {
    glyph_with(&pc_bindings::current(), action, context, camera)
}

fn glyph_with(profile: &Profile, action: u32, context: u32, camera: bool) -> Option<Glyph> {
    use Key::*;
    const KEYS: &[(&str, Key)] = &[
        ("MAP", Map),
        ("CAMERA", Camera),
        ("HOLSTER", WeaponWheel),
        ("LOADOUT", WeaponWheel),
        ("AIM", Aim),
        ("PHONE", Phone),
        ("PHONE_SCANNER", Phone),
        ("RADIO_TOGGLE", RadioToggle),
        ("RADIO_MENU", CoverRadio),
        ("HUD", Radar),
        ("HUD_NAVIGATE", Radar),
        ("DETONATE", Grenade),
        ("SWITCH_CHARACTER", Character),
        ("SPRINT", Sprint),
        ("DUCK", Crouch),
        ("REST", Crouch),
        ("PAUSE", Pause),
        ("COVER", CoverRadio),
        ("JUMP", Jump),
        ("MELEE", Melee),
        ("LOOK_BEHIND", LookBehind),
        ("SWITCH_SHOULDER", Shoulder),
        ("QUICK_SWAP", QuickSwap),
        ("DUCK_AIM", Crouch),
        ("ACCURATE_AIM", PrecisionAim),
        ("QUICK_THROW", Grenade),
        ("VEHICLE_BRAKE", Brake),
        ("VEHICLE_ACCELERATE", Throttle),
        ("VEHICLE_INDICATE_LEFT", SignalLeft),
        ("VEHICLE_INDICATE_RIGHT", SignalRight),
        ("VEHICLE_HORN", Horn),
        ("VEHICLE_EXIT", EnterVehicle),
        ("VEHICLE_HEADLIGHTS", Headlights),
        ("VEHICLE_HANDBRAKE", Handbrake),
        ("VEHICLE_ILO", Phone),
        ("VEHICLE_MENU", CoverRadio),
        ("VEHICLE_DUCK", VehicleDuck),
        ("CYCLE_BRAKE", Brake),
        ("CYCLE_BRAKE_REAR", Brake),
        ("CYCLE_BRAKE_FRONT", CycleFrontBrake),
        ("CYCLE_BRAKE_BELL", Horn),
        ("CYCLE_PEDAL", Throttle),
        ("CYCLE_DISMOUNT", EnterVehicle),
        ("CYCLE_SPRINT", CycleSprint),
        ("CYCLE_BUNNYHOP", CycleJump),
        ("AIRCRAFT_THROTTLE_DOWN", Brake),
        ("AIRCRAFT_THROTTLE_UP", Throttle),
        ("AIRCRAFT_YAW_LEFT", SteerLeft),
        ("AIRCRAFT_YAW_RIGHT", SteerRight),
        ("AIRCRAFT_UNDERCARRIAGE", LandingGear),
        ("MELEE_ATTACK", Melee),
        ("MELEE_GRAPPLE", Attack),
        ("MELEE_DODGE", Jump),
        ("MELEE_LOCK_ON", Aim),
        ("SWIM_SPEED", Sprint),
        ("SWIM_DIVE", Dive),
        ("SWIM_STRAFE", Aim),
        ("PARACHUTE_LEFT", ParachuteLeft),
        ("PARACHUTE_RIGHT", ParachuteRight),
        ("PARACHUTE_DETACH", EnterVehicle),
    ];
    let is = |name| action == title_hash(name);
    let one = |key| Glyph::one(profile.cap(key));
    let group = |actions, art| Glyph::keys(profile, actions, art);
    Some(if is("ATTACK") {
        if context == 5 {
            Glyph::alternatives(profile, FlightAttack)
        } else {
            one(Attack)
        }
    } else if is("RADIO_MENU") && context == 3 {
        one(RadioToggle)
    } else if is("AIM") && context == 0 {
        group(&[Aim, Interact], None)
    } else if is("CYCLE_PEDAL_SPRINT") {
        group(&[Throttle, CycleSprint], None)
    } else if is("ENTER_INTERACT") {
        group(&[EnterVehicle, Interact], None)
    } else if is("PARACHUTE_OPEN") {
        group(&[EnterVehicle, Attack], None)
    } else if is("TOUCHPAD_CONDITIONAL") {
        one(if camera { Camera } else { Map })
    } else if is("MOVE") || is("PARACHUTE_TURN") {
        group(MOVE, Some(17))
    } else if is("VEHICLE_TURN") || is("CYCLE_TURN") {
        group(STEER, Some(19))
    } else if is("SWIM_SURFACE") {
        group(&[Backward, Sprint], None)
    } else if is("AIRCRAFT_PITCH_ROLL") {
        group(FLIGHT, Some(20))
    } else if is("SCOPE_ZOOM_IN") {
        if profile.is_default(ZoomIn) {
            Glyph::one(21)
        } else {
            one(ZoomIn)
        }
    } else if is("SCOPE_ZOOM_OUT") {
        if profile.is_default(ZoomOut) {
            Glyph::one(22)
        } else {
            one(ZoomOut)
        }
    } else if is("LOOK") {
        Glyph::one(26)
    } else {
        one(KEYS
            .iter()
            .find_map(|&(name, key)| is(name).then_some(key))?)
    })
}

unsafe extern "C" fn substitute_preview_keycap(regs: *mut Regs) {
    let regs = unsafe { &mut *regs };
    if regs.rcx == 0 {
        return;
    }
    // The checked call site passes this string to the game's string copy.
    let original = unsafe { CStr::from_ptr(regs.rcx as *const i8) }.to_bytes();
    if let Some(input) = original.strip_prefix(b"~PCPAD_") {
        let slot = input
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .fold(0u8, |n, byte| {
                n.saturating_mul(10).saturating_add(*byte - b'0')
            });
        let hold = usize::from(input.ends_with(b"PromptStyle=1~"));
        let mut mapped = Glyph::one(slot);
        if let Some(row) = SLOTS.iter().position(|id| *id == slot) {
            {
                let preview = PREVIEW.lock().unwrap_or_else(|error| error.into_inner());
                if let Some(key) = preview.key(row, hold) {
                    mapped = key;
                }
                #[cfg(feature = "diagnostics")]
                if *TRACE {
                    let action = preview.action(row, hold);
                    let mut seen = SEEN.lock().unwrap_or_else(|error| error.into_inner());
                    if seen.insert((preview.scheme, preview.context, slot, hold, mapped)) {
                        eprintln!(
                            "PC keycap scheme={:08x} context={:08x} slot={slot} hold={hold} action={action:08x} glyph={mapped:?}",
                            preview.scheme, preview.context
                        );
                    }
                }
            }
        }
        if (4..=39).contains(&slot) {
            regs.rcx = token(mapped, hold) as u64;
        }
    }
}

unsafe extern "C" fn parse_keycap(regs: *mut Regs) {
    let regs = unsafe { &mut *regs };
    if regs.rdx == 0 || regs.r8 == 0 || ICON_PARSE.get().is_some() {
        return;
    }
    let original = unsafe { CStr::from_ptr(regs.rdx as *const i8) }.to_bytes();
    let source = original.strip_prefix(b"~").unwrap_or(original);
    let mapping =
        if let Some(input) = source.strip_prefix(b"INPUT_33|PromptId=CrimsonKey") {
            let digits = input
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if !(2..=2 * PROMPT_KEYS).contains(&digits) || digits % 2 != 0 {
                return;
            }
            let mut glyph = Glyph {
                caps: [0; PROMPT_KEYS],
                len: (digits / 2) as u8,
            };
            for (cap, pair) in glyph.caps.iter_mut().zip(input[..digits].chunks_exact(2)) {
                *cap = 10 * (pair[0] - b'0') + pair[1] - b'0';
                if !matches!(*cap, 4..=39 | 58..=68 | 74..=89) {
                    return;
                }
            }
            let hold = match &input[digits..] {
                b"" | b"~" => 0,
                b",PromptStyle=1" | b",PromptStyle=1~" => 1,
                _ => return,
            };
            let native = if hold == 0 { c"~INPUT_33~" } else { c"~INPUT_33|PromptStyle=1~" };
            regs.rdx = native.as_ptr() as u64;
            IconMapping::Explicit(glyph)
        } else {
            let (mode, preset, _) = gameinput::title_keyboard_context();
            if let Some((glyph, replacement)) =
                resolve_actions(original, &pc_bindings::current(), mode, preset)
            {
                if let Some(replacement) = replacement {
                    regs.rdx = replacement as u64;
                }
                IconMapping::Action(glyph)
            } else if [b"INPUT_".as_slice(), b"INPUTHC_", b"INPUTGROUP_", b"ACTION_"]
                .iter().any(|prefix| source.starts_with(prefix))
            {
                #[cfg(feature = "diagnostics")]
                if source.starts_with(b"INPUTHC_") && original.len() <= 128 {
                    static UNRESOLVED: LazyLock<Mutex<HashSet<Box<[u8]>>>> =
                        LazyLock::new(Mutex::default);
                    let mut seen = UNRESOLVED.lock().unwrap_or_else(|error| error.into_inner());
                    if seen.len() < 128 && !seen.contains(original) {
                        seen.insert(original.into());
                        eprintln!("PC prompt using native button lookup in {mode:?}: {}", String::from_utf8_lossy(original));
                    }
                }
                IconMapping::Physical
            } else {
                return;
            }
        };
    ICON_PARSE.set(Some(IconOverride {
        resume: regs.ret,
        output: regs.r8 as *mut u32,
        mapping,
    }));
    regs.ret = PARSED.load(Ordering::Relaxed) as u64;
}

#[derive(Clone, Copy)]
enum Prompt {
    Binding(Key),
    Fixed(u8),
    Keys(&'static [Key], Option<u8>),
    Alternatives(Key),
    PhysicalButton(u8),
    Trigger(usize),
}

struct NamedPrompt {
    name: &'static str,
    prompt: Prompt,
}

impl NamedPrompt {
    fn glyph(&self, profile: &Profile, mode: Mode, preset: Preset) -> Option<Glyph> {
        Some(match self.prompt {
            Prompt::Binding(key) => Glyph::one(profile.cap(key)),
            Prompt::Fixed(cap) => Glyph::one(cap),
            Prompt::Keys(keys, artwork) => Glyph::keys(profile, keys, artwork),
            Prompt::Alternatives(key) => Glyph::alternatives(profile, key),
            Prompt::PhysicalButton(icon) => {
                let key = gameinput::title_panel_key(profile, mode, icon).or_else(|| {
                    with_physical_keys(|active| {
                        if std::ptr::eq(&*active.profile, profile)
                            && (active.mode, active.preset) == (mode, preset)
                        {
                            active.keys[usize::from(icon)]
                        } else {
                            gameinput::physical_prompt_keys(profile, mode, preset, false)[usize::from(icon)]
                        }
                    })
                })?;
                Glyph::one(crimson_core::pc_keys::keycap(key)?)
            }
            Prompt::Trigger(side) => Glyph::one(profile.cap(preset.trigger_keys(mode)?[side])),
        })
    }
}

macro_rules! named_prompts {
    ($($($name:literal)|+ => $prompt:expr,)+) => {
        const NAMED_PROMPTS: &[NamedPrompt] = &[
            $($(NamedPrompt { name: $name, prompt: $prompt },)+)+
        ];
    };
}

use Key::*;
use Prompt::*;
named_prompts! {
    "INPUT_FRONTEND_ACCEPT" | "INPUT_GAME_MENU_ACCEPT" => PhysicalButton(30),
    "INPUT_FRONTEND_CANCEL" | "INPUT_GAME_MENU_CANCEL" => PhysicalButton(31),
    "INPUT_FRONTEND_PAUSE"
    | "INPUT_FRONTEND_PAUSE_ALTERNATE"
    | "INPUT_MINIGAME_ARCADE_PAUSE" => Binding(Pause),
    "INPUT_FRONTEND_LB" | "INPUT_GAME_MENU_TAB_LEFT" => PhysicalButton(34),
    "INPUT_FRONTEND_RB" | "INPUT_GAME_MENU_TAB_RIGHT" => PhysicalButton(36),
    "INPUT_FRONTEND_X" | "INPUT_GAME_MENU_OPTION" => PhysicalButton(32),
    "INPUT_FRONTEND_Y" | "INPUT_GAME_MENU_EXTRA_OPTION" => PhysicalButton(33),
    "INPUT_FRONTEND_RS" | "INPUT_GAME_MENU_RS" => PhysicalButton(25),
    "INPUT_FRONTEND_LS" => PhysicalButton(16),
    "INPUT_FRONTEND_SELECT" => PhysicalButton(39),
    "INPUT_FRONTEND_DELETE" => Binding(DeleteItem),
    "INPUT_FRONTEND_UP" | "INPUT_GAME_MENU_UP" => PhysicalButton(4),
    "INPUT_FRONTEND_DOWN" | "INPUT_GAME_MENU_DOWN" => PhysicalButton(5),
    "INPUT_FRONTEND_LEFT" | "INPUT_GAME_MENU_LEFT" => PhysicalButton(6),
    "INPUT_FRONTEND_RIGHT" | "INPUT_GAME_MENU_RIGHT" => PhysicalButton(7),
    "INPUTGROUP_MOVE" => Keys(MOVE, Some(17)),
    "INPUTGROUP_LOOK" | "INPUT_LOOK_LR" | "INPUTGROUP_MINIGAME_FISHING_RSTICK_ALL" => Fixed(26),
    "INPUTGROUP_FRONTEND_MAP_ROTATE_ALL" | "INPUTGROUP_GAME_MENU_RSTICK_ALL" => Keys(&[LookUp, LookLeft, LookDown, LookRight], None),
    "INPUTGROUP_GAME_MENU_LSTICK_ALL" => Keys(MOVE, Some(17)),
    "INPUTGROUP_GAME_MENU_ALL" => Keys(MENU, Some(9)),
    "INPUTGROUP_GAME_MENU_LR" => Keys(&[MenuLeft, MenuRight], Some(11)),
    "INPUTGROUP_GAME_MENU_UD" => Keys(&[MenuUp, MenuDown], Some(10)),
    "INPUTGROUP_SNIPER_ZOOM_SECONDARY" => Keys(&[ZoomIn, ZoomOut], None),
    "INPUT_MOVE_UP_ONLY" => Binding(Forward),
    "INPUT_MOVE_UD" => Keys(&[Forward, Backward], Some(18)),
    "INPUT_MOVE_LR" => Keys(&[Left, Right], Some(19)),
    "INPUT_ENTER" | "INPUT_VEH_EXIT" | "INPUT_PARACHUTE_DETACH" => Binding(EnterVehicle),
    "ACTION_INTERACT"
    | "ACTION_INTERACT_AIM"
    | "INPUT_INTERACT_LOCKON"
    | "INPUT_INTERACT_LOCKON_TOGGLE"
    | "INPUT_CONTEXT"
    | "INPUT_PICKUP"
    | "INPUT_CONTEXT_Y"
    | "INPUT_INTERACT_LOCKON_POS" => Binding(Interact),
    "INPUT_VEH_HORN" | "INPUT_VEH_CAR_BOOST" | "INPUT_VEH_PUSHBIKE_BELL" => Binding(Horn),
    "INPUT_JUMP" | "INPUT_MELEE_BLOCK" | "INPUT_CONTEXT_A" | "INPUT_INTERACT_LOCKON_A" => Binding(Jump),
    "INPUT_VEH_HANDBRAKE" => Binding(Handbrake),
    "INPUT_DIVE" => Binding(Dive),
    "INPUT_VEH_PUSHBIKE_JUMP" => Binding(CycleJump),
    "INPUT_SPRINT" | "INPUT_MINIGAME_ARCADE_SURVIVOR_SPRINT" => Binding(Sprint),
    "INPUT_COVER" => Binding(CoverRadio),
    "INPUT_RELOAD"
    | "INPUT_VEH_RELOAD"
    | "INPUT_VEHICLE_MELEE"
    | "INPUT_MELEE_ATTACK"
    | "INPUT_MINIGAME_ARCADE_TWINSHOOTER_RELOAD" => Binding(Melee),
    "INPUT_DUCK" | "INPUT_CONTEXT_B" => Binding(Crouch),
    "INPUT_ATTACK"
    | "INPUT_VEH_ATTACK"
    | "INPUT_VEH_BOAT_ATTACK"
    | "INPUT_VEH_CAR_ATTACK"
    | "INPUT_PARACHUTE_ATTACK"
    | "INPUT_MELEE_GRAPPLE" => Binding(Attack),
    "INPUT_AIM" | "INPUT_VEH_AIM" | "INPUT_MELEE_STRAFE" => Binding(Aim),
    "INPUT_SCRIPT_LT" | "INPUT_CONTEXT_LT" => Trigger(0),
    "INPUT_SCRIPT_RT" | "INPUT_CONTEXT_RT" => Trigger(1),
    "INPUT_VEH_FLY_ATTACK" | "INPUT_VEH_PLANE_ATTACK" => Alternatives(FlightAttack),
    "INPUT_VEH_FLY_YAW_LEFT" | "INPUT_VEH_PLANE_YAW_LEFT" => Binding(SteerLeft),
    "INPUT_VEH_FLY_YAW_RIGHT" | "INPUT_VEH_PLANE_YAW_RIGHT" => Binding(SteerRight),
    "INPUT_VEH_PLANE_PITCH_UD" => Keys(&[PitchDown, PitchUp], None),
    "INPUT_VEH_PLANE_PITCH_UP_ONLY" => Binding(PitchUp),
    "INPUT_ACCURATE_AIM" => Binding(PrecisionAim),
    "INPUT_SWITCH_SHOULDER" => Binding(Shoulder),
    "INPUT_QUICK_SWAP_WEAPON"
    | "INPUT_SELECT_NEXT_WHEEL"
    | "INPUT_MINIGAME_ARCADE_HUNTER_WEAPON_NEXT"
    | "INPUT_MINIGAME_ARCADE_TWINSHOOTER_WEAPON_NEXT" => Binding(QuickSwap),
    "INPUT_LOOK_BEHIND" => Binding(LookBehind),
    "INPUT_MAP" => Binding(Map),
    "INPUT_NEXT_CAMERA" => Binding(Camera),
    "INPUT_SELECT_WEAPON"
    | "INPUT_TOGGLE_HOLSTER"
    | "INPUT_VEH_TOGGLE_HOLSTER"
    | "INPUT_PARACHUTE_TOGGLE_HOLSTER"
    | "INPUT_OPEN_WHEEL_MENU"
    | "INPUT_DRAW_WEAPON" => Binding(WeaponWheel),
    "INPUT_REVEAL_HUD" | "INPUT_SELECT_RADAR_MODE" => Binding(Radar),
    "INPUT_CHARACTER_WHEEL" | "INPUT_SWITCH_CHARACTER" | "INPUT_SHOW_SWITCH_CHARACTER" => Binding(Character),
    "ACTION_OPEN_VEHICLE_MENU" | "INPUT_VEH_OPEN_VEHICLE_MENU" => Binding(CoverRadio),
    "INPUT_PHONE" | "INPUT_CELLPHONE_UP" => Binding(Phone),
    "INPUT_DETONATE" | "INPUT_QUICK_THROW" => Binding(Grenade),
    "INPUT_VEH_ACCELERATE"
    | "INPUT_VEH_CAR_ACCELERATE"
    | "INPUT_VEH_BOAT_ACCELERATE"
    | "INPUT_VEH_FLY_THROTTLE_UP"
    | "INPUT_VEH_PLANE_THROTTLE_UP"
    | "INPUT_VEH_PUSHBIKE_PEDAL" => Binding(Throttle),
    "INPUT_VEH_BRAKE"
    | "INPUT_VEH_CAR_BRAKE"
    | "INPUT_VEH_BOAT_BRAKE"
    | "INPUT_VEH_FLY_THROTTLE_DOWN"
    | "INPUT_VEH_PLANE_THROTTLE_DOWN"
    | "INPUT_VEH_PUSHBIKE_REAR_BRAKE" => Binding(Brake),
    "INPUT_VEH_HEADLIGHT" | "INPUT_VEH_HEADLIGHT_NEXT" => Binding(Headlights),
    "INPUT_VEH_DUCK" => Binding(VehicleDuck),
    "INPUT_VEH_PUSHBIKE_SPRINT" => Binding(CycleSprint),
    "INPUT_VEH_PUSHBIKE_FRONT_BRAKE" => Binding(CycleFrontBrake),
    "INPUT_PARACHUTE_BRAKE_LEFT" => Binding(ParachuteLeft),
    "INPUT_PARACHUTE_BRAKE_RIGHT" => Binding(ParachuteRight),
    "INPUT_VEH_INDICATOR_LEFT" => Binding(SignalLeft),
    "INPUT_VEH_INDICATOR_RIGHT" => Binding(SignalRight),
    "INPUT_DIVE_ASCEND" => Keys(&[Backward, Sprint], None),
    "INPUT_PARACHUTE_DEPLOY" => Keys(&[EnterVehicle, Attack], None),
    "INPUT_CINEMATIC_CAM" => Binding(Cinematic),
    "INPUT_FOCUS_CAM" | "INPUT_INTERACT_LOCKON_STUDY_BINOCULARS" => Binding(Focus),
    "INPUT_TAG_TARGET" => Binding(TagTarget),
    "ACTION_DISCARD_THROW" => Binding(Discard),
    "INPUT_INTERACT_LOCKON_NEG"
    | "INPUT_INTERACT_NEG"
    | "INPUT_RACE_QUIT"
    | "INPUT_WEAPON_SPECIAL_THREE" => Binding(AlternateAction),
    "INPUT_DANCE_FLOURISH"
    | "INPUT_MINIGAME_ARCADE_SURVIVOR_MEDKIT"
    | "INPUT_MINIGAME_ARCADE_TWINSHOOTER_POWER"
    | "INPUT_MINIGAME_FISHING_MANUAL_REEL_IN"
    | "INPUT_PARACHUTE_SMOKE"
    | "INPUT_RACE_RESPAWN"
    | "INPUT_SPECIAL_ABILITY"
    | "INPUT_VEH_DROP_PROJECTILE"
    | "INPUT_VEH_QUICK_ABILITY_TAP"
    | "INPUT_WEAPON_SPECIAL" => Binding(ExtraAction),
}

fn named_prompt(action: &[u8]) -> Option<&'static NamedPrompt> {
    static BY_HASH: LazyLock<HashMap<u32, &'static NamedPrompt>> = LazyLock::new(|| {
        NAMED_PROMPTS
            .iter()
            .map(|prompt| (title_hash(prompt.name), prompt))
            .collect()
    });
    if let Some(hex) = action.strip_prefix(b"INPUTHC_0x") {
        if hex.len() != 8 {
            return None;
        }
        return BY_HASH
            .get(&u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?)
            .copied();
    }
    let prompt = BY_HASH.get(&title_hash(std::str::from_utf8(action).ok()?))?;
    (prompt.name.as_bytes() == action).then_some(*prompt)
}

/// The title joins contextual actions with commas before appending the
/// style fields. Resolve the whole sequence before the native parse so the
/// title can still supply the availability and hold metadata.
fn resolve_actions(
    original: &[u8],
    profile: &Profile,
    mode: Mode,
    preset: Preset,
) -> Option<(Glyph, Option<*const i8>)> {
    let source = original.strip_prefix(b"~").unwrap_or(original);
    let actions = source
        .split(|byte| matches!(byte, b'|' | b'~'))
        .next()?;
    // Literal artwork is resolved using the native result after parsing.
    if !actions.starts_with(b"INPUT") && !actions.starts_with(b"ACTION_") {
        return None;
    }
    let mut glyph = Glyph { caps: [0; PROMPT_KEYS], len: 0 };
    let single_hash = actions.starts_with(b"INPUTHC_") && !actions.contains(&b',');
    let mut single_name = None;
    for action in actions.split(|&byte| byte == b',') {
        let prompt = named_prompt(action)?;
        if single_hash {
            single_name = Some(prompt.name);
        }
        glyph.extend(prompt.glyph(profile, mode, preset)?.as_slice())?;
    }
    // Single hashes use the existing named-parser bridge. For a group the
    // native formatter already supplies a compound token, so leave that
    // token intact when the game's parser reads its gesture and options.
    let replacement = single_name.map(|name| named_token(original, actions.len(), name));
    (glyph.len > 0).then_some((glyph, replacement))
}

fn named_token(original: &[u8], actions_len: usize, name: &str) -> *const i8 {
    static RESOLVED: LazyLock<Mutex<HashMap<Box<[u8]>, CString>>> = LazyLock::new(Mutex::default);
    let mut tokens = RESOLVED.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(token) = tokens.get(original) {
        return token.as_ptr();
    }
    let leading = usize::from(original.starts_with(b"~"));
    let mut label = original[..leading].to_vec();
    label.extend_from_slice(name.as_bytes());
    label.extend_from_slice(&original[leading + actions_len..]);
    let token = CString::new(label).unwrap();
    let ptr = token.as_ptr();
    tokens.insert(original.into(), token);
    ptr
}

fn physical_icon(id: u32, physical: &PhysicalKeys) -> Option<Glyph> {
    let cap = |id: usize| crimson_core::pc_keys::keycap(physical.keys.get(id).copied().flatten()?);
    let directions: &[usize] = match id {
        8 => return Some(Glyph::one(8)), // A neutral D-pad illustration.
        9 => &[4, 6, 5, 7],
        10 => &[4, 5],
        11 => &[6, 7],
        17 | 20 | 58 => &[12, 14, 13, 15],
        18 => &[12, 13],
        19 => &[14, 15],
        26 | 29 | 59 => &[21, 23, 22, 24],
        27 => &[21, 22],
        28 => &[23, 24],
        _ => return Some(Glyph::one(cap(usize::try_from(id).ok()?)?)),
    };
    let mouse_stick = if physical.preset == Preset::LeftHanded { 12 } else { 21 };
    if *MOUSE_LOOK && physical.mode != Mode::Menu && directions == [mouse_stick, mouse_stick + 2, mouse_stick + 1, mouse_stick + 3] {
        return Some(Glyph::one(26));
    }
    let mut glyph = Glyph { caps: [0; PROMPT_KEYS], len: 0 };
    for &direction in directions {
        glyph.extend(&[cap(direction)?])?;
    }
    let artwork = match glyph.as_slice() {
        [4, 6, 5, 7] => Some(9),
        [4, 5] => Some(10),
        [6, 7] => Some(11),
        [12, 14, 13, 15] => Some(17),
        [12, 13] => Some(18),
        [14, 15] => Some(19),
        [88, 85, 86, 87] => Some(20),
        _ => None,
    };
    Some(artwork.map_or(glyph, Glyph::one))
}

fn physical_keycaps(symbols: &[u32], physical: &PhysicalKeys) -> Option<Glyph> {
    let mut glyph = Glyph { caps: [0; PROMPT_KEYS], len: 0 };
    for &id in symbols {
        glyph.extend(physical_icon(id, physical)?.as_slice())?;
    }
    (glyph.len > 0).then_some(glyph)
}

fn parsed_keycap(mapping: IconMapping, kind: u32, symbols: &[u32]) -> Option<Glyph> {
    match mapping {
        IconMapping::Explicit(glyph) if matches!(kind, 1 | 5) && symbols == [33] => Some(glyph),
        IconMapping::Action(glyph) if kind == 5 => Some(glyph),
        IconMapping::Physical if matches!(kind, 1 | 5) => {
            with_physical_keys(|keys| physical_keycaps(symbols, keys))
        }
        _ => None,
    }
}

unsafe extern "C" fn set_parsed_keycap(rax: u64, resume: *mut u64) {
    let Some(icon) = ICON_PARSE.take() else {
        return;
    };
    // SAFETY: the output belongs to the caller of the native decoder and
    // contains six icon slots, the count and the marker type.
    unsafe {
        resume.write(icon.resume);
        if rax as u8 == 0 {
            return;
        }
        let dwords = icon.output;
        let count = dwords.add(6).read() as usize;
        if !(1..=PROMPT_KEYS).contains(&count) {
            return;
        }
        let kind = dwords.add(7).read();
        if !matches!(kind, 1 | 5) {
            return;
        }
        let symbols = std::slice::from_raw_parts(dwords, count);
        let Some(glyph) = parsed_keycap(icon.mapping, kind, symbols) else {
            return;
        };
        for (at, &cap) in glyph.as_slice().iter().enumerate() {
            dwords.add(at).write(u32::from(cap));
        }
        dwords.add(6).write(u32::from(glyph.len));
    }
}

unsafe extern "C" fn update_preview(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let preview = regs.rcx as usize;
    // The original routine looks up these two fields in the title's
    // layout and context tables.
    let scheme = unsafe { ((preview + 0x438) as *const u32).read_unaligned() };
    let context = unsafe { ((preview + 0x43c) as *const u32).read_unaligned() };
    let base = IMAGE.load(Ordering::Relaxed);
    let camera = view_camera(base).unwrap_or(false);
    {
        let mut state = PREVIEW.lock().unwrap_or_else(|error| error.into_inner());
        if state.provider != preview || state.scheme != scheme || state.context != context {
            *state = Preview::default();
        }
        state.provider = preview;
        state.scheme = scheme;
        state.context = context;
        state.camera = camera;
    }
    #[cfg(feature = "diagnostics")]
    if *TRACE {
        eprintln!(
            "PC preview context scheme={scheme:08x} context={context:08x} object={preview:#x}"
        );
    }
}

unsafe extern "C" fn start_row(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let offset = (regs.r9 as usize).wrapping_sub(regs.rcx as usize);
    let row = (offset % 0x3c == 0 && offset / 0x3c < SLOTS.len()).then_some(offset / 0x3c);
    let state = PREVIEW.lock().unwrap_or_else(|error| error.into_inner());
    ROW.set(row.filter(|_| state.provider == regs.rcx as usize));
}

unsafe extern "C" fn read_preview_action(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let base = IMAGE.load(Ordering::Relaxed);
    let caller = (regs.ret as usize).wrapping_sub(base);
    if matches!(caller, 0x2390159 | 0x239022f) {
        if let Some(row) = ROW.get() {
            let hold = usize::from(caller == 0x239022f);
            PREVIEW
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .rows[row][hold] = regs.rdx as u32;
        }
    }
}

unsafe extern "C" fn refresh_row_icon(regs: *mut Regs) {
    let regs = unsafe { &*regs };
    let Some(row) = ROW.get() else {
        return;
    };
    let changed = {
        let mut state = PREVIEW.lock().unwrap_or_else(|error| error.into_inner());
        if regs.rcx as usize != state.provider + row * 0x3c + 0x39 {
            return;
        }
        let new = [state.key(row, 0), state.key(row, 1)];
        std::mem::replace(&mut state.rendered_rows[row], new) != new
    };
    if !changed {
        return;
    }
    let base = IMAGE.load(Ordering::Relaxed);
    let publisher = unsafe { ((base + 0x9e24da8) as *const usize).read() };
    if publisher != 0 {
        // The original setter publishes the hold property only when its value
        // changes. Refresh its icon binding when the action changes even if
        // both actions use the same hold style. The setter restores the value.
        unsafe { (regs.rcx as *mut u8).write(1 ^ (regs.rdx as u8 & 1)) };
    }
}

pub(super) unsafe fn install(base: usize) -> anyhow::Result<()> {
    IMAGE.store(base, Ordering::Relaxed);
    let after = after_stub(set_parsed_keycap)?;
    PARSED.store(after, Ordering::Relaxed);
    // SAFETY: these positions belong to the checked title image and the
    // hook helpers verify the original instructions before writing.
    unsafe {
        redirect_call(
            base + 0x22edcc8,
            base + 0x4fb5bf0,
            substitute_preview_keycap,
        )
        .and_then(|_| {
            hook_entry(
                base + 0x5b6c900,
                &[0x41, 0x57, 0x41, 0x56, 0x41, 0x55],
                parse_keycap,
            )
        })
        .and_then(|_| {
            hook_entry(
                base + 0x238fd00,
                &[0x56, 0x57, 0x48, 0x83, 0xec, 0x28],
                update_preview,
            )
        })
        .and_then(|_| {
            hook_entry(
                base + 0x2390070,
                &[0x56, 0x57, 0x55, 0x53, 0x48, 0x83, 0xec, 0x58],
                start_row,
            )
        })
        .and_then(|_| {
            hook_entry(
                base + 0x2390250,
                &[0x41, 0x57, 0x41, 0x56, 0x56],
                read_preview_action,
            )
        })
        .and_then(|_| redirect_call(base + 0x238fb11, base + 0xb84c10, refresh_row_icon))
        .and_then(|_| redirect_call(base + 0x238fb27, base + 0xb84c10, refresh_row_icon))
    }?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_follow_actions_across_all_native_preview_contexts() {
        let profile = Profile::default();
        for (action, context, expected) in [
            ("JUMP", 0, &[58][..]),
            ("ENTER_INTERACT", 0, &[24, 23]),
            ("AIM", 0, &[35, 23]),
            ("AIM", 7, &[35]),
            ("ATTACK", 4, &[37]),
            ("ATTACK", 5, &[35, 58]),
            ("VEHICLE_ACCELERATE", 4, &[12]),
            ("VEHICLE_BRAKE", 4, &[13]),
            ("CYCLE_BRAKE_FRONT", 6, &[61]),
            ("SWIM_SURFACE", 2, &[13, 59]),
            ("PARACHUTE_LEFT", 3, &[61]),
            ("RADIO_MENU", 3, &[67]),
            ("RADIO_MENU", 2, &[61]),
            ("ACCURATE_AIM", 7, &[68]),
        ] {
            assert_eq!(
                glyph_with(&profile, title_hash(action), context, false)
                    .unwrap()
                    .as_slice(),
                expected,
                "{action}"
            );
        }
        assert_eq!(
            glyph_with(&profile, title_hash("TOUCHPAD_CONDITIONAL"), 0, true),
            Some(Glyph::one(66))
        );
    }

    #[test]
    fn remapping_the_boat_pedal_and_menu_updates_their_game_prompts() {
        let profile =
            Profile::parse("Action.Throttle = N\nAction.Accept = F\nAction.Forward = U\n");
        assert!(
            profile.is_err(),
            "U is already an alternate activity action"
        );
        let profile = Profile::parse(
            "Action.Throttle = N\nAction.Accept = F\nAction.Forward = H\nAction.TagTarget = W\n",
        )
        .unwrap();
        assert_eq!(
            glyph_with(&profile, title_hash("VEHICLE_ACCELERATE"), 4, false),
            Some(Glyph::one(75))
        );
        assert_eq!(
            named_prompt(b"INPUT_VEH_BOAT_ACCELERATE").unwrap().glyph(
                &profile,
                Mode::Drive,
                Preset::Default
            ),
            Some(Glyph::one(75))
        );
        assert_eq!(
            named_prompt(b"INPUT_FRONTEND_ACCEPT").unwrap().glyph(
                &profile,
                Mode::Menu,
                Preset::Default
            ),
            Some(Glyph::one(24))
        );
        assert_eq!(
            named_prompt(b"INPUTGROUP_MOVE")
                .unwrap()
                .glyph(&profile, Mode::Walk, Preset::Default)
                .unwrap()
                .as_slice(),
            &[28, 14, 13, 15]
        );
    }

    #[test]
    fn captured_preview_and_prompt_inventory_when_available() {
        let Some(file) = std::env::var_os("CRIMSON_PROMPT_INVENTORY") else {
            return;
        };
        let text = std::fs::read_to_string(file).unwrap();
        let profile = Profile::default();
        let (mut preview, mut names, mut raw) = (0, 0, 0);
        for line in text.lines() {
            let (source, action) = line.split_once('\t').unwrap();
            let found = if source == "named" {
                if action
                    .strip_prefix("INPUT_")
                    .is_some_and(|part| part.parse::<u8>().is_ok())
                {
                    raw += 1;
                    continue; // Literal slots already select the keyboard artwork.
                }
                names += 1;
                named_prompt(action.as_bytes())
                    .and_then(|prompt| {
                        let mode = if matches!(prompt.prompt, Prompt::PhysicalButton(_)) { Mode::Menu } else { Mode::Walk };
                        prompt.glyph(&profile, mode, Preset::Default)
                    })
            } else {
                preview += 1;
                glyph_with(&profile, title_hash(action), source.parse().unwrap(), false)
            };
            assert!(found.is_some(), "{source} {action}");
        }
        assert_eq!((preview, names, raw), (457, 104, 18));
    }

    #[test]
    fn native_action_hashes_keep_interaction_separate_from_vehicles_and_menus() {
        let default = Profile::default();
        let profile = Profile::parse("Action.Interact = N\nAction.Focus = E").unwrap();
        let checks: &[(&[u8], &[u8], Mode, &Profile, u8)] = &[
            (
                b"INPUTHC_0xd51b784f",
                b"INPUT_CONTEXT_Y",
                Mode::Walk,
                &default,
                23,
            ),
            (
                b"INPUTHC_0xf2bb78bb",
                b"ACTION_INTERACT",
                Mode::Walk,
                &profile,
                75,
            ),
            (
                b"INPUTHC_0xf8982f00",
                b"INPUT_INTERACT_LOCKON",
                Mode::Walk,
                &default,
                23,
            ),
            (
                b"INPUTHC_0xcefd9220",
                b"INPUT_ENTER",
                Mode::Walk,
                &default,
                24,
            ),
        ];
        for &(hashed, named, mode, profile, cap) in checks {
            let resolved = named_prompt(hashed).unwrap();
            assert_eq!(resolved.name.as_bytes(), named);
            assert_eq!(
                resolved.glyph(profile, mode, Preset::Default),
                Some(Glyph::one(cap)),
            );
        }
        let marker = b"~INPUTHC_0xd51b784f|PromptStyle=1~";
        let (_, rewritten) =
            resolve_actions(marker, &default, Mode::Walk, Preset::Default).unwrap();
        assert_eq!(
            unsafe { CStr::from_ptr(rewritten.unwrap()) }.to_bytes(),
            b"~INPUT_CONTEXT_Y|PromptStyle=1~",
        );
        assert!(named_prompt(b"INPUTHC_0x00000000").is_none());
        assert!(named_prompt(b"INPUTHC_0xd51b784f-unknown").is_none());
        for prompt in NAMED_PROMPTS {
            let hashed = format!("INPUTHC_0x{:08x}", title_hash(prompt.name));
            assert_eq!(named_prompt(hashed.as_bytes()).unwrap().name, prompt.name);
        }
    }

    #[test]
    fn contextual_prompt_resolves_each_action_and_keeps_native_options() {
        let profile = Profile::default();
        let marker = b"~INPUTHC_0xd51b784f,INPUTHC_0xcefd9220|PromptStyle=1~";
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            let (glyph, replacement) = resolve_actions(marker, &profile, Mode::Walk, preset).unwrap();
            assert_eq!(glyph.as_slice(), &[profile.cap(Key::Interact), profile.cap(Key::EnterVehicle)]);
            assert!(replacement.is_none());
        }
        let mixed = b"INPUT_CONTEXT_Y,INPUTHC_0xcefd9220|PromptStyle=1,PromptId=Door";
        let (glyph, replacement) = resolve_actions(mixed, &profile, Mode::Walk, Preset::Default).unwrap();
        assert_eq!(glyph.as_slice(), &[profile.cap(Key::Interact), profile.cap(Key::EnterVehicle)]);
        assert!(replacement.is_none());
        let unknown = b"INPUTHC_0xd51b784f,INPUTHC_0x00000000";
        assert!(resolve_actions(unknown, &profile, Mode::Walk, Preset::Default).is_none());
    }

    #[test]
    fn script_triggers_and_classic_bicycle_use_their_real_keys() {
        let profile = Profile::default();
        let left = named_prompt(b"INPUT_SCRIPT_LT").unwrap();
        let right = named_prompt(b"INPUT_CONTEXT_RT").unwrap();
        for (mode, preset, left_cap, right_cap) in [
            (Mode::Walk, Preset::Default, 35, 37),
            (Mode::Walk, Preset::LeftHanded, 37, 35),
            (Mode::Swim, Preset::Classic, 35, 37),
            (Mode::Passenger, Preset::LeftHanded, 37, 35),
            (Mode::Drive, Preset::Default, 13, 12),
            (Mode::Drive, Preset::LeftHanded, 12, 13),
            (Mode::Fly, Preset::Classic, 13, 12),
            (Mode::Bicycle, Preset::Classic, 13, 61),
            (Mode::Bicycle, Preset::LeftHanded, 12, 13),
            (Mode::Parachute, Preset::Default, 61, 23),
            (Mode::Parachute, Preset::LeftHanded, 23, 61),
        ] {
            assert_eq!(
                [
                    left.glyph(&profile, mode, preset),
                    right.glyph(&profile, mode, preset)
                ],
                [Some(Glyph::one(left_cap)), Some(Glyph::one(right_cap))],
                "{mode:?} {preset:?}",
            );
        }
        assert!(
            left.glyph(&profile, Mode::Menu, Preset::LeftHanded)
                .is_none()
        );
        assert_eq!(
            glyph_with(&profile, title_hash("CYCLE_PEDAL_SPRINT"), 6, false)
                .unwrap()
                .as_slice(),
            &[12, 65],
        );
    }

    #[test]
    fn the_literal_book_controls_and_other_captured_slots_use_real_buttons() {
        let profile = Arc::new(Profile::default());
        for preset in [Preset::Default, Preset::Classic, Preset::LeftHanded] {
            let mode = Mode::Walk;
            let physical = PhysicalKeys {
                keys: gameinput::physical_prompt_keys(&profile, mode, preset, false),
                profile: profile.clone(),
                mode,
                preset,
                camera: false,
            };
            let book = physical_keycaps(&[34, 36, 33, 31], &physical).unwrap();
            assert_eq!(book.as_slice(), &[34, 36, 33, 31]);
            for slot in [4, 5, 6, 7, 16, 17, 25, 26, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39] {
                assert!(physical_icon(slot, &physical).is_some(), "{preset:?} icon {slot}");
            }
            let native_interact = physical_keycaps(&[33], &physical).unwrap();
            assert_eq!(native_interact.as_slice(), &[33]);
            assert_eq!(
                resolve_actions(b"INPUT_CONTEXT_Y|PromptStyle=1", &profile, mode, preset)
                    .unwrap().0.as_slice(),
                &[23],
            );
            assert!(physical_keycaps(&[33, 100], &physical).is_none());
        }
    }

    #[test]
    fn the_original_x_button_uses_the_live_control_scheme() {
        let profile = Profile::default();
        let option = named_prompt(b"INPUT_GAME_MENU_OPTION").unwrap();
        assert_eq!(option.glyph(&profile, Mode::Menu, Preset::Classic), Some(Glyph::one(32)));
        assert_eq!(option.glyph(&profile, Mode::Walk, Preset::Default), Some(Glyph::one(32)));
        assert_eq!(option.glyph(&profile, Mode::Walk, Preset::Classic), Some(Glyph::one(58)));
    }

    #[test]
    fn keyboard_only_icons_are_not_reinterpreted_as_original_pad_positions() {
        let marker = token(Glyph::one(24), 1);
        let token = unsafe { CStr::from_ptr(marker) };
        assert_eq!(token.to_bytes(), b"~INPUT_33|PromptId=CrimsonKey24,PromptStyle=1~");
        assert_eq!(parsed_keycap(IconMapping::Explicit(Glyph::one(24)), 1, &[33]), Some(Glyph::one(24)));
    }

    #[test]
    fn replacing_icon_symbols_keeps_the_native_style_and_payload() {
        let mut output = [0u32; 16];
        output[0] = 33;
        output[6] = 1;
        output[7] = 1;
        output[11] = 17;
        let mut return_address = 0;
        ICON_PARSE.set(Some(IconOverride {
            resume: 5,
            output: output.as_mut_ptr(),
            mapping: IconMapping::Explicit(Glyph::keys(
                &Profile::default(),
                &[Key::EnterVehicle, Key::Interact],
                None,
            )),
        }));
        unsafe { set_parsed_keycap(1, &mut return_address) };
        assert_eq!(
            (
                output[0],
                output[1],
                output[6],
                output[7],
                output[11],
                return_address
            ),
            (24, 23, 2, 1, 17, 5)
        );
    }
}
