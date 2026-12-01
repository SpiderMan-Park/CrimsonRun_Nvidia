//! GameInput owns the standard keyboard mappings. This hook supplies only
//! actions that need a separate PC key from their controller equivalent.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crimson_hle::modules::gameinput::{self, TitleKeyboardMode as Mode};
use crimson_loader::callhook::{Regs, redirect_call};

use super::pc_bindings::{self, Key};

mod context;
use context::VehicleSeat;

pub(super) const TITLE: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const CONTROL_PRESET: usize = 0xab77b5c;
const MANAGER: usize = 0xab77b90;
const DESCRIPTORS: usize = 0xab7a320;
const FRAME_UPDATE: usize = 0x223303a;
const UPDATE_TARGET: usize = 0x41cb8e0;
const SET_ACTION: usize = 0x41cc420;
const ACTION_COUNT: usize = 858;
#[cfg(test)]
const RMB: u8 = 2;

static IMAGE: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Action {
    CharacterWheel = 40,
    SwitchCharacter = 41,
    SelectWheel = 24,
    Jump = 49,
    EnterVehicle = 50,
    DrawWeapon = 53,
    SpecialAbility = 59,
    Pickup = 77,
    TagTarget = 85,
    Detonate = 91,
    Context = 101,
    WeaponSpecial = 103,
    Dive = 105,
    QuickThrow = 109,
    FocusCam = 112,
    RadarMode = 130,
    CinematicCam = 138,
    ContextA = 147,
    ContextB = 148,
    ContextY = 150,
    VehicleAim = 162,
    VehicleDuck = 167,
    VehicleExit = 169,
    DropProjectile = 198,
    VehicleAbility = 200,
    OpenParachute = 335,
    DetachParachute = 336,
    BrakeParachuteLeft = 343,
    BrakeParachuteRight = 344,
    ParachuteSmoke = 345,
    DeleteItem = 409,
    InteractLockon = 528,
    InteractLockonToggle = 529,
    InteractLockonNeg = 532,
    InteractLockonPos = 533,
    InteractLockonA = 538,
    InteractNeg = 541,
    StudyBinoculars = 547,
    ManualReel = 667,
    Interact = 677,
    Discard = 689,
    InteractAim = 690,
    DiveAscend = 724,
    DanceFlourish = 729,
    HunterWeapon = 753,
    TwinReload = 755,
    TwinPower = 756,
    TwinWeapon = 757,
    SurvivorSprint = 807,
    SurvivorMedkit = 809,
    ArcadePause = 810,
    RaceRespawn = 830,
    RaceQuit = 831,
    WeaponSpecialThree = 834,
}

fn keyboard_mode(seat: VehicleSeat, enabled: impl Fn(Action) -> bool) -> Mode {
    use Action::*;
    match seat {
        VehicleSeat::Menu => Mode::Menu,
        VehicleSeat::Driver => Mode::Drive,
        VehicleSeat::AircraftPilot => Mode::Fly,
        VehicleSeat::Bicycle => Mode::Bicycle,
        VehicleSeat::Passenger => Mode::Passenger,
        VehicleSeat::None
            if enabled(DetachParachute)
                && enabled(BrakeParachuteLeft)
                && enabled(BrakeParachuteRight) =>
        {
            Mode::Parachute
        }
        VehicleSeat::None if enabled(DiveAscend) || (enabled(Dive) && !enabled(Jump)) => Mode::Swim,
        VehicleSeat::None => Mode::Walk,
    }
}

struct Binding {
    active: [bool; ACTION_COUNT],
    grenade: Option<Action>,
    vehicle: Option<Action>,
    activities: [Option<Action>; 2],
    #[cfg(feature = "diagnostics")]
    observed_mode: Option<Mode>,
}

impl Binding {
    const fn new() -> Self {
        Self {
            active: [false; ACTION_COUNT],
            grenade: None,
            vehicle: None,
            activities: [None; 2],
            #[cfg(feature = "diagnostics")]
            observed_mode: None,
        }
    }

    fn requests(
        &mut self,
        mode: Mode,
        down: impl Fn(u8) -> bool,
        mouse_aim: bool,
        enabled: impl Fn(Action) -> bool,
        mut request: impl FnMut(Action, bool),
    ) {
        use Action::*;
        let profile = pc_bindings::current();
        let action_down = |key| profile.down(key, &down);
        let mut emit = |action, pressed| {
            if pressed && enabled(action) {
                request(action, true);
            }
        };
        if mode == Mode::Menu {
            self.grenade = None;
            self.vehicle = None;
            self.activities = [None; 2];
            emit(DeleteItem, action_down(Key::DeleteItem));
            return;
        }
        let vehicle_action = match mode {
            Mode::Drive | Mode::Fly | Mode::Bicycle | Mode::Passenger => VehicleExit,
            Mode::Parachute => DetachParachute,
            _ if enabled(OpenParachute) && !enabled(Jump) => OpenParachute,
            _ => EnterVehicle,
        };
        if action_down(Key::EnterVehicle) {
            // Seating can change while the key is held. The same press
            // must never enter and then exit the vehicle.
            let selected = *self.vehicle.get_or_insert(vehicle_action);
            emit(selected, selected == vehicle_action);
        } else {
            self.vehicle = None;
        }

        emit(
            if enabled(CharacterWheel) {
                CharacterWheel
            } else {
                SwitchCharacter
            },
            action_down(Key::Character),
        );
        emit(CinematicCam, action_down(Key::Cinematic));
        if mode == Mode::Drive {
            emit(VehicleDuck, action_down(Key::VehicleDuck));
        }
        if matches!(mode, Mode::Drive | Mode::Bicycle | Mode::Passenger) {
            emit(VehicleAim, action_down(Key::Aim));
        }
        if vehicle_action == OpenParachute && action_down(Key::Attack) {
            emit(OpenParachute, true);
        }

        if mode == Mode::Walk {
            for action in [
                InteractLockon,
                InteractLockonToggle,
                Interact,
                InteractAim,
                Context,
                Pickup,
                ContextY,
                InteractLockonPos,
            ] {
                emit(action, action_down(Key::Interact));
            }
            for (action, key) in [
                (FocusCam, Key::Focus),
                (StudyBinoculars, Key::Focus),
                (TagTarget, Key::TagTarget),
                (Discard, Key::Discard),
                (ContextA, Key::Jump),
                (InteractLockonA, Key::Jump),
                (ContextB, Key::Crouch),
                (DrawWeapon, Key::WeaponWheel),
                (RadarMode, Key::Radar),
                (SelectWheel, Key::QuickSwap),
                (HunterWeapon, Key::QuickSwap),
                (TwinWeapon, Key::QuickSwap),
                (TwinReload, Key::Melee),
                (SurvivorSprint, Key::Sprint),
                (ArcadePause, Key::Pause),
            ] {
                emit(action, action_down(key));
            }
        }
        // These contextual aliases have one binding. Resolve a single
        // enabled action if the menu or activity advertises several.
        let (extra, alternate): (&[Action], &[Action]) = match mode {
            Mode::Walk => (
                &[
                    ManualReel,
                    SurvivorMedkit,
                    TwinPower,
                    DanceFlourish,
                    RaceRespawn,
                    SpecialAbility,
                    WeaponSpecial,
                ],
                &[InteractLockonNeg, InteractNeg, RaceQuit, WeaponSpecialThree],
            ),
            Mode::Drive | Mode::Bicycle | Mode::Fly => {
                (&[RaceRespawn, VehicleAbility, DropProjectile], &[RaceQuit])
            }
            Mode::Parachute => (&[ParachuteSmoke], &[]),
            _ => (&[], &[]),
        };
        for ((choices, key), selected) in
            [(extra, Key::ExtraAction), (alternate, Key::AlternateAction)]
                .into_iter()
                .zip(&mut self.activities)
        {
            if !action_down(key) {
                *selected = None;
            } else {
                if selected.is_none() {
                    *selected = choices.iter().copied().find(|&action| enabled(action));
                }
                if let Some(action) = *selected {
                    emit(action, choices.contains(&action));
                }
            }
        }
        if mode != Mode::Walk || !action_down(Key::Grenade) {
            self.grenade = None;
        } else {
            let action = *self.grenade.get_or_insert_with(|| {
                if mouse_aim && enabled(QuickThrow) {
                    QuickThrow
                } else {
                    Detonate
                }
            });
            emit(action, true);
        }
    }
}

static BINDING: Mutex<Binding> = Mutex::new(Binding::new());

#[derive(Clone, Copy)]
#[repr(C)]
struct Descriptor {
    index: u16,
    kind: u8,
    reserved: u8,
}

struct TitleInput {
    base: usize,
    pool: usize,
    kind: u8,
}

impl TitleInput {
    unsafe fn current(base: usize) -> Option<Self> {
        let manager = base + MANAGER;
        let pool = unsafe { ((manager + 0x48) as *const usize).read() };
        let kind = unsafe { ((manager + 0x2785) as *const u8).read() };
        (pool != 0 && kind != 0).then_some(Self { base, pool, kind })
    }

    fn enabled(&self, action: usize) -> Option<Descriptor> {
        let descriptor = unsafe {
            ((self.base + DESCRIPTORS) as *const Descriptor)
                .add(action)
                .read()
        };
        if descriptor.index == 0 || descriptor.kind != self.kind {
            return None;
        }
        let entry = self.pool + usize::from(descriptor.index) * 0x160;
        let flags = unsafe { ((entry + 0x158) as *const u8).read() };
        (flags & 2 != 0).then_some(descriptor)
    }

    fn send(&self, desc: &Descriptor, pressed: bool) {
        let set: unsafe extern "system" fn(*mut c_void, *const Descriptor, f32) =
            unsafe { std::mem::transmute(self.base + SET_ACTION) };
        unsafe {
            set(
                (self.base + MANAGER) as _,
                desc,
                if pressed { 1.0 } else { 0.0 },
            )
        };
    }
}

pub(super) fn view_camera(base: usize) -> Option<bool> {
    // The checked title supplies the settings object. Its fallback getter
    // assumes the settings provider has been initialized.
    let direct = unsafe { ((base + 0x78aef40) as *const *const u8).read_volatile() };
    if direct.is_null() {
        let provider = unsafe { ((base + 0xaad3ce0) as *const *const usize).read_volatile() };
        if provider.is_null() || unsafe { provider.add(1).read() } == 0 {
            return None;
        }
    }
    let settings: unsafe extern "system" fn() -> *const u8 =
        unsafe { std::mem::transmute(base + 0x1f6aac0) };
    let settings = unsafe { settings() };
    (!settings.is_null())
        .then(|| unsafe { settings.add(0x214).cast::<u32>().read_unaligned() } != 0)
}

unsafe extern "C" fn keyboard_update(_: *mut Regs) {
    let base = IMAGE.load(Ordering::Relaxed);
    let seat = unsafe { context::current(base) };
    let input = unsafe { TitleInput::current(base) };
    let enabled = |action| {
        input
            .as_ref()
            .is_some_and(|input| input.enabled(action as usize).is_some())
    };
    let mode = keyboard_mode(seat, enabled);
    let preset = unsafe { ((base + CONTROL_PRESET) as *const u32).read_volatile() };
    gameinput::set_gameplay_preset(preset);
    if let Some(camera) = view_camera(base) {
        gameinput::set_gameplay_view_camera(camera);
    }
    let Some(keys) = gameinput::take_title_keys(mode) else {
        return;
    };
    let mut binding = BINDING.lock().unwrap_or_else(|error| error.into_inner());
    #[cfg(feature = "diagnostics")]
    let trace = std::env::var_os("CRIMSON_ACTION_TRACE").is_some_and(|enabled| enabled == "1");
    #[cfg(feature = "diagnostics")]
    if trace && binding.observed_mode != Some(mode) {
        eprintln!("PC keyboard seat {seat:?} mode {mode:?} preset={preset}");
        binding.observed_mode = Some(mode);
    }
    let Some(input) = &input else { return };
    let mut wanted = [false; ACTION_COUNT];
    binding.requests(
        mode,
        |key| keys.down(key),
        pc_bindings::current().down(Key::Aim, |key| keys.held(key)),
        enabled,
        |action, down| {
            wanted[action as usize] = down;
        },
    );
    // Release aliases first if the title has two action IDs for one entry.
    for state in [false, true] {
        for (id, (&down, active)) in wanted.iter().zip(&mut binding.active).enumerate() {
            if down != state || (!down && !*active) {
                continue;
            }
            if let Some(desc) = input.enabled(id) {
                input.send(&desc, down);
                #[cfg(feature = "diagnostics")]
                if trace && down != *active {
                    eprintln!(
                        "PC keyboard action {mode:?} id={id} state={down} selector={}",
                        desc.index
                    );
                }
                *active = down;
            } else {
                *active = false;
            }
        }
    }
}

pub(super) unsafe fn install(base: usize) -> anyhow::Result<()> {
    IMAGE.store(base, Ordering::Relaxed);
    unsafe { redirect_call(base + FRAME_UPDATE, base + UPDATE_TARGET, keyboard_update) }?;
    gameinput::enable_title_keys();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Action::*;

    fn requests(binding: &mut Binding, mode: Mode, keys: &[u8]) -> Vec<Action> {
        let mut result = Vec::new();
        binding.requests(
            mode,
            |key| keys.contains(&key),
            keys.contains(&RMB),
            |_| true,
            |action, down| {
                if down {
                    result.push(action);
                }
            },
        );
        result
    }

    #[test]
    fn the_vehicle_and_ui_contexts_use_the_seat_even_with_no_action_registered() {
        for (seat, mode) in [
            (VehicleSeat::Driver, Mode::Drive),
            (VehicleSeat::Passenger, Mode::Passenger),
            (VehicleSeat::AircraftPilot, Mode::Fly),
            (VehicleSeat::Bicycle, Mode::Bicycle),
            (VehicleSeat::Menu, Mode::Menu),
        ] {
            assert_eq!(keyboard_mode(seat, |_| false), mode);
        }
        assert_eq!(
            keyboard_mode(VehicleSeat::None, |action| action == Jump),
            Mode::Walk
        );
    }

    #[test]
    fn ordinary_vehicle_and_menu_controls_have_no_parallel_title_action() {
        let mut binding = Binding::new();
        assert!(requests(&mut binding, Mode::Drive, b"WSADHER").is_empty());
        assert!(requests(&mut binding, Mode::Fly, b"WSAD").is_empty());
        assert!(requests(&mut binding, Mode::Menu, b"WSFEXCYRG").is_empty());
        assert_eq!(requests(&mut binding, Mode::Drive, b"X"), [VehicleDuck]);
    }

    #[test]
    fn foot_interaction_and_grenade_keep_their_separate_actions() {
        let mut binding = Binding::new();
        let interaction = requests(&mut binding, Mode::Walk, b"E");
        assert!(interaction.contains(&InteractLockon));
        assert!(interaction.contains(&Interact));
        assert_eq!(requests(&mut binding, Mode::Walk, b"F"), [EnterVehicle]);
        assert!(requests(&mut binding, Mode::Drive, b"F").is_empty());
        requests(&mut binding, Mode::Drive, b"");
        assert_eq!(requests(&mut binding, Mode::Drive, b"F"), [VehicleExit]);
        assert_eq!(requests(&mut binding, Mode::Walk, b"G"), [Detonate]);
        requests(&mut binding, Mode::Walk, b"");
        assert_eq!(
            requests(&mut binding, Mode::Walk, &[RMB, b'G']),
            [QuickThrow]
        );
        assert_eq!(requests(&mut binding, Mode::Walk, b"G"), [QuickThrow]);
    }
}
