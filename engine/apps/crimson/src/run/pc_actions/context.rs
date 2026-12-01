//! Seat and menu detection ported from VIctory-NVIDIA (GPL-3.0).
//! Source: https://github.com/trustno1-coder/VIctory-NVIDIA/blob/41adb55167fa778fcaa5dc36fa18a1fa8dacd657/crates/victory-hle/src/mousehook.rs
//! Runs on the title input thread, using the already hash-checked 1.0.2.1 image.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VehicleSeat {
    Menu,
    None,
    Driver,
    AircraftPilot,
    Bicycle,
    Passenger,
}

/// UI / Frontend / Pause / Radial wheel globals (RVAs from preferred base `0x140000000`).
const UI_FRONTEND_ACTIVE: usize = 0x0984_8c01;
const USER_PAUSE: usize = 0x0abb_e2e0;
const MENU_PAUSE: usize = 0x0abb_e2e1;
const SYS_PAUSE: usize = 0x0744_6278;
const EXTRA_PAUSE: usize = 0x0745_3ed0;
const UI_MODAL_MGR: usize = 0x09e2_4df8;
const LOCAL_PLAYER: usize = 0x0ab5_6e38;
const UI_HUD_MGR: usize = 0x0999_abd8;
const HUD_STD_STATE_VFN: usize = 0x04df_8430;

/// Entity & ECS globals for pure-memory vehicle/seat detection (v1.0.2.1, base `0x140000000`).
const ENTITY_TYPE_VEHICLE: u8 = 2; // pool[2] (`0x0abb_e7d0`), handle bits `0x0004_0000`
const ENTITY_TYPE_PED: u8 = 3; // pool[3] (`0x0abb_6918`), handle bits `0x0006_0000`
const INVALID_HANDLE_IDX: u32 = 0x0001_ffff;

/// `CVehicleModelInfo` (`[veh + 0x20]`) aircraft check (`0x140193530`, `0x14213bce0`, `0x14031a9bb`).
const MODEL_TYPE_MASK: u8 = 0x07;
const MODEL_TYPE_VEHICLE: u8 = 5; // `(u8 [model_info + 0x99] & 7) == 5` (`MI_TYPE_VEHICLE`)
const VEH_MODEL_TYPE_OFF: u64 = 0x1dc; // `u32` `eVehicleType`: 0=car, 1=plane, 2=quad, 5=heli, 6=blimp, 7=bike, 8=bicycle, 9..=11=boat, 12..=13=train
const VEH_TYPE_AIRCRAFT_MASK: u32 = 0x62; // `(1 << 1) | (1 << 5) | (1 << 6)`: plane, heli, blimp

/// `CPed` (`0x60000`) ECS component table (`0x144dd7540`, `0x144da10f0`).
const PED_COMP_STRIDE: usize = 0x0abb_eecc; // u32 stride per ped index
const PED_COMP_MAP: usize = 0x0abb_eed8; // *const u16 (0xffff = absent)
const PED_COMP_POOLS: usize = 0x0abb_eee8; // *const u8: +comp*16 = base ptr (u64), +comp*16+8 = elem size (u64)
const PED_COMP_VEH_ALT: usize = 0x46; // fallback seated vehicle ptr (`+0xdb2 & 1`, `+0xda0`)
const PED_COMP_VEHICLE: usize = 0x47; // primary ped-vehicle state (`+0x10 & 0x20`, `+0x898`)
const PED_IN_VEHICLE_BIT: u32 = 0x20;

/// `CPed::ms_pPool` (`0x144eb3809`) & `ENTITY_POOLS[3]` (`0x0abb_e7c0 + 3 * 8`) fallback.
const PED_POOL: usize = 0x0abb_6918;
const ENTITY_POOL_PED: usize = 0x0abb_e7d8;

/// Global per-entity-type ECS registry (`0x144eb3780`, inline table at `base + 0x0abb_f3b0`, stride `0x238`).
/// Offset `+0x77` holds the `CSeatComponent` slot index (`0xff` = absent); `seat_comp + 0x40` is `CSeatManager`.
const GLOBAL_COMP_REGISTRY: usize = 0x0abb_f3b0;
const GLOBAL_COMP_REG_STRIDE: usize = 0x238;
const VEH_SEAT_COMP_SLOT_OFF: usize = 0x77;

/// Verified RAGE `joaat` HUD component hashes (`0x14012ac20`, `0x1427899c7`, `0x1427899e9`).
const HUD_QUICK_SELECT: u32 = 0x2c79_0e9c; // joaat("hud_quick_select"): Weapon / Equipment / Radio wheel
const HUD_PAUSE_MENU: u32 = 0x01c4_6ad2; // joaat("pause_menu")
const HUD_SHOP_MENU: u32 = 0x4ce0_2008; // joaat("shop_menu")

fn ptr_ok(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 3) == 0
}

fn ptr_ok_u16(at: u64) -> bool {
    at >= 0x1_0000 && (at >> 47) == 0 && (at & 1) == 0
}

unsafe fn hud_comp_visible(base: usize, entries: u64, count: usize, hash: u32) -> bool {
    let mut lo = 0usize;
    let mut hi = count;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        // SAFETY: caller verified `entries` points into a `count`-entry sorted table.
        let entry = entries + (mid * 16) as u64;
        let entry_hash = unsafe { (entry as *const u32).read_unaligned() };
        match entry_hash.cmp(&hash) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let comp = unsafe { ((entry + 8) as *const u64).read_unaligned() };
                if !ptr_ok(comp) {
                    return false;
                }
                let vtbl = unsafe { (comp as *const u64).read_unaligned() };
                if !ptr_ok(vtbl) {
                    return false;
                }
                let vfn = unsafe { ((vtbl + 0x28) as *const u64).read_unaligned() };
                if vfn != (base + HUD_STD_STATE_VFN) as u64 {
                    return false;
                }
                // Matches `0x1452295a0`: state == 2, suppress == 0, and visibility bits `((vis & 2) != 0) || ((vis & 1) == 0)`.
                let state = unsafe { ((comp + 0x3a) as *const u8).read() };
                if state != 2 {
                    return false;
                }
                let suppress = unsafe { ((comp + 0x38) as *const u16).read_unaligned() };
                if suppress != 0 {
                    return false;
                }
                let vis = unsafe { ((comp + 0x34) as *const u32).read_unaligned() };
                return (vis & 2) != 0 || (vis & 1) == 0;
            }
        }
    }
    false
}

unsafe fn is_menu_or_paused(base: usize, local_player: u64) -> bool {
    // SAFETY: The caller verifies the exact title build before using its data RVAs.
    unsafe {
        if *((base + UI_FRONTEND_ACTIVE) as *const u8) != 0
            || *((base + USER_PAUSE) as *const u8) != 0
            || *((base + MENU_PAUSE) as *const u8) != 0
            || *((base + SYS_PAUSE) as *const u8) != 0
            || local_player == 0
        {
            return true;
        }
        let mgr = ((base + UI_HUD_MGR) as *const u64).read_unaligned();
        if ptr_ok(mgr) {
            let entries = ((mgr + 0x20) as *const u64).read_unaligned();
            let count = ((mgr + 0x28) as *const u16).read_unaligned() as usize;
            if (1..=4096).contains(&count) && ptr_ok(entries) {
                if hud_comp_visible(base, entries, count, HUD_PAUSE_MENU)
                    || hud_comp_visible(base, entries, count, HUD_SHOP_MENU)
                {
                    return true;
                }
                if hud_comp_visible(base, entries, count, HUD_QUICK_SELECT) {
                    return false;
                }
            }
        }
        if ((base + EXTRA_PAUSE) as *const u32).read_unaligned() != 0 {
            return true;
        }
        let modal_mgr = ((base + UI_MODAL_MGR) as *const u64).read_unaligned();
        if ptr_ok(modal_mgr) && ((modal_mgr + 0x14) as *const u32).read_unaligned() != 0 {
            return true;
        }
    }
    false
}

/// Resolves an entity's ECS component pointer from a `(stride, map, pools)` table.
///
/// Matches GTA 6 v1.0.2.1 (`0x144e63d10` / `0x14529f640` / `0x140adfb80` / `0x144fc0920`).
unsafe fn ecs_slot_ptr(
    ent_idx: usize,
    stride: usize,
    map: u64,
    pools: u64,
    comp_id: usize,
) -> Option<u64> {
    if ent_idx == INVALID_HANDLE_IDX as usize
        || !(1..=512).contains(&stride)
        || comp_id >= stride
        || !ptr_ok_u16(map)
        || !ptr_ok(pools)
    {
        return None;
    }
    // SAFETY: `map` and `pools` were validated with `ptr_ok_u16`/`ptr_ok`, and `comp_id < stride`.
    unsafe {
        let slot = (map as *const u16)
            .add(ent_idx * stride + comp_id)
            .read_unaligned();
        if slot == 0xffff {
            return None;
        }
        let pool_base = ((pools + (comp_id * 16) as u64) as *const u64).read_unaligned();
        let elem_size = ((pools + (comp_id * 16 + 8) as u64) as *const u64).read_unaligned();
        if !ptr_ok(pool_base) || !(1..=0x4_0000).contains(&elem_size) {
            return None;
        }
        let comp = pool_base.checked_add(u64::from(slot).checked_mul(elem_size)?)?;
        ptr_ok(comp).then_some(comp)
    }
}

unsafe fn typed_ecs_comp(
    base: usize,
    stride_rva: usize,
    map_rva: usize,
    pools_rva: usize,
    ent_handle: u32,
    expected_type_bits: u32,
    comp_id: usize,
) -> Option<u64> {
    if (ent_handle & 0x003e_0000) != expected_type_bits {
        return None;
    }
    let ent_idx = (ent_handle & INVALID_HANDLE_IDX) as usize;
    // SAFETY: `base` points to the mapped game image and the RVA triple points inside `.data`.
    unsafe {
        let stride = ((base + stride_rva) as *const u32).read_unaligned() as usize;
        let map = ((base + map_rva) as *const u64).read_unaligned();
        let pools = ((base + pools_rva) as *const u64).read_unaligned();
        ecs_slot_ptr(ent_idx, stride, map, pools, comp_id)
    }
}

unsafe fn ped_ecs_comp(base: usize, ped_handle: u32, comp_id: usize) -> Option<u64> {
    // SAFETY: caller ensures `base` points to the game image (or synthetic test arena).
    unsafe {
        typed_ecs_comp(
            base,
            PED_COMP_STRIDE,
            PED_COMP_MAP,
            PED_COMP_POOLS,
            ped_handle,
            0x0006_0000,
            comp_id,
        )
    }
}

unsafe fn ped_from_pool_ref(base: usize, ped_ref: u32) -> Option<u64> {
    let idx = ped_ref & INVALID_HANDLE_IDX;
    if idx == INVALID_HANDLE_IDX {
        return None;
    }
    // SAFETY: reads `CPed::ms_pPool` (`0x144eb3809`) or `ENTITY_POOLS[3]` guarded by `ptr_ok` & masks.
    unsafe {
        let mut pool = ((base + PED_POOL) as *const u64).read_unaligned();
        if !ptr_ok(pool) {
            pool = ((base + ENTITY_POOL_PED) as *const u64).read_unaligned();
        }
        if !ptr_ok(pool) {
            return None;
        }
        let storage = (pool as *const u64).read_unaligned();
        let elem_size = u64::from(((pool + 0x08) as *const u32).read_unaligned());
        let flags_ptr = ((pool + 0x28) as *const u64).read_unaligned();
        let occ_mask = ((pool + 0x30) as *const u32).read_unaligned();
        if !ptr_ok(storage)
            || !ptr_ok(flags_ptr)
            || occ_mask == 0
            || !(1..=0x4_0000).contains(&elem_size)
        {
            return None;
        }
        let flag = ((flags_ptr + u64::from(idx) * 4) as *const u32).read_unaligned();
        if (flag & occ_mask) != occ_mask || (flag & 0x07fe_0000) != (ped_ref & 0xfffe_0000) {
            return None;
        }
        let ped = storage.checked_add(u64::from(idx).checked_mul(elem_size)?)?;
        if ptr_ok(ped) && ((ped + 0x30) as *const u8).read() == ENTITY_TYPE_PED {
            Some(ped)
        } else {
            None
        }
    }
}

unsafe fn vehicle_ped_is_in(base: usize, local_player: u64, ped_handle: u32) -> Option<u64> {
    if !ptr_ok(local_player) {
        return None;
    }
    // SAFETY: verifies `local_player` entity type is `CPed` (3), then queries `0x47` (`0x144dd7540`,
    // `+0x10 & 0x20` + `+0x898`) with `0x46` (`0x144da10f0`, `+0xdb2 & 1` + `+0xda0`) fallback.
    unsafe {
        if ((local_player + 0x30) as *const u8).read() != ENTITY_TYPE_PED {
            return None;
        }
        if let Some(comp47) = ped_ecs_comp(base, ped_handle, PED_COMP_VEHICLE) {
            let flags = ((comp47 + 0x10) as *const u32).read_unaligned();
            let veh = ((comp47 + 0x898) as *const u64).read_unaligned();
            if (flags & PED_IN_VEHICLE_BIT) != 0
                && ptr_ok(veh)
                && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE
            {
                return Some(veh);
            }
        }
        if let Some(comp46) = ped_ecs_comp(base, ped_handle, PED_COMP_VEH_ALT)
            && (((comp46 + 0xdb2) as *const u8).read() & 1) != 0
        {
            let veh = ((comp46 + 0xda0) as *const u64).read_unaligned();
            if ptr_ok(veh) && ((veh + 0x30) as *const u8).read() == ENTITY_TYPE_VEHICLE {
                return Some(veh);
            }
        }
        None
    }
}

unsafe fn veh_seat_comp(base: usize, veh_handle: u32) -> Option<u64> {
    if (veh_handle & 0x003e_0000) != 0x0004_0000 {
        return None;
    }
    let ent_idx = (veh_handle & INVALID_HANDLE_IDX) as usize;
    if ent_idx == INVALID_HANDLE_IDX as usize {
        return None;
    }
    let type_idx = ((veh_handle >> 17) & 0x1f) as usize;
    // SAFETY: reads `GLOBAL_COMP_REGISTRY` (`0x144eb3780`) at `base + 0x0abb_f3b0`.
    unsafe {
        let reg = base + GLOBAL_COMP_REGISTRY + type_idx * GLOBAL_COMP_REG_STRIDE;
        let stride = ((reg + 0x14) as *const u32).read_unaligned() as usize;
        let comp_slot = *((reg + VEH_SEAT_COMP_SLOT_OFF) as *const u8) as usize;
        if comp_slot == 0xff {
            return None;
        }
        let map = ((reg + 0x20) as *const u64).read_unaligned();
        let pools = ((reg + 0x30) as *const u64).read_unaligned();
        ecs_slot_ptr(ent_idx, stride, map, pools, comp_slot)
    }
}

unsafe fn is_ped_driver_of_vehicle(base: usize, veh: u64, local_player: u64) -> bool {
    // SAFETY: queries `0x144eb3750` + `0x144eb37f0` `CSeatManager` (`seat_comp + 0x40`)
    // and resolves the driver seat pool reference via `CPed::ms_pPool`.
    unsafe {
        let veh_handle = ((veh + 0x9c) as *const u32).read_unaligned();
        let Some(seat_comp) = veh_seat_comp(base, veh_handle) else {
            return false;
        };
        let seat_mgr = seat_comp + 0x40;
        let driver_seat = *(seat_mgr as *const u8) as usize;
        if driver_seat > 0x0f {
            return false;
        }
        let ped_ref = ((seat_mgr + 0x44 + (driver_seat * 4) as u64) as *const u32).read_unaligned();
        ped_from_pool_ref(base, ped_ref) == Some(local_player)
    }
}

unsafe fn vehicle_model_type(veh: u64) -> Option<u32> {
    let veh_untagged = veh & !0x0f;
    if !ptr_ok(veh_untagged) {
        return None;
    }
    // SAFETY: `veh_untagged` is a validated `CVehicle` (`+0x20` = `CVehicleModelInfo*`,
    // `0x140193530` / `0x14213bce0`); `+0x99 & 7 == 5` verifies `MI_TYPE_VEHICLE` and
    // `+0x1dc` holds `eVehicleType` (`0x62` bitmask = 1 Plane, 5 Heli, 6 Blimp per `0x14031a9bb`).
    unsafe {
        let model_info = ((veh_untagged + 0x20) as *const u64).read_unaligned();
        if !ptr_ok(model_info) {
            return None;
        }
        if (((model_info + 0x99) as *const u8).read() & MODEL_TYPE_MASK) != MODEL_TYPE_VEHICLE {
            return None;
        }
        let veh_type = ((model_info + VEH_MODEL_TYPE_OFF) as *const u32).read_unaligned();
        Some(veh_type)
    }
}

unsafe fn vehicle_seat_for_player(base: usize, local_player: u64) -> VehicleSeat {
    if !ptr_ok(local_player) {
        return VehicleSeat::None;
    }
    // SAFETY: `local_player` is pointer-validated before reading `+0x9c` handle and ECS state.
    unsafe {
        let ped_handle = ((local_player + 0x9c) as *const u32).read_unaligned();
        let Some(veh) = vehicle_ped_is_in(base, local_player, ped_handle) else {
            return VehicleSeat::None;
        };
        if is_ped_driver_of_vehicle(base, veh, local_player) {
            match vehicle_model_type(veh) {
                Some(8) => VehicleSeat::Bicycle,
                Some(kind) if kind <= 6 && (VEH_TYPE_AIRCRAFT_MASK >> kind) & 1 != 0 => {
                    VehicleSeat::AircraftPilot
                }
                _ => VehicleSeat::Driver,
            }
        } else {
            VehicleSeat::Passenger
        }
    }
}

/// # Safety
/// The input hook must be on the title thread for the exact supported image.
pub(super) unsafe fn current(base: usize) -> VehicleSeat {
    // SAFETY: the image hash was checked before installing the input hook.
    unsafe {
        let local_player = ((base + LOCAL_PLAYER) as *const u64).read_unaligned();
        if is_menu_or_paused(base, local_player) {
            VehicleSeat::Menu
        } else {
            vehicle_seat_for_player(base, local_player)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn write_u64(buf: &mut [u8], off: usize, val: u64) {
        unsafe { buf.as_mut_ptr().add(off).cast::<u64>().write_unaligned(val) };
    }

    unsafe fn write_u32(buf: &mut [u8], off: usize, val: u32) {
        unsafe { buf.as_mut_ptr().add(off).cast::<u32>().write_unaligned(val) };
    }

    #[test]
    fn vehicle_seat_distinguishes_none_driver_passenger_and_exited_driver() {
        let mut arena = vec![0u8; 0x0ac0_0000];
        let base = arena.as_ptr() as usize;

        let ped_idx = 2usize;
        let ped_handle: u32 = 0x0046_0000 | (ped_idx as u32);
        let other_ped_idx = 5usize;
        let other_ped_handle: u32 = 0x0046_0000 | (other_ped_idx as u32);
        let veh_idx = 3usize;
        let veh_handle: u32 = 0x0444_0000 | (veh_idx as u32); // type_idx = (>>17) & 0x1f = 2 (`CVehicle`)

        let mut ped_storage = [0u8; 8 * 0x100];
        let mut ped_flags = [0u32; 8];
        let mut ped_pool = [0u8; 0x40];
        let ped_storage_ptr = ped_storage.as_ptr() as u64;
        let player_ptr = ped_storage_ptr + (ped_idx * 0x100) as u64;

        let mut non_ped = [0u8; 0x100];
        #[repr(C, align(16))]
        struct AlignedVeh([u8; 0x100]);
        #[repr(C, align(8))]
        struct AlignedModelInfo([u8; 0x200]);
        let mut veh = AlignedVeh([0u8; 0x100]);
        let veh_ptr = veh.0.as_ptr() as u64;
        let mut model_info = AlignedModelInfo([0u8; 0x200]);
        let model_info_ptr = model_info.0.as_ptr() as u64;

        let ped_stride = 0x50usize;
        let mut ped_map = vec![0xffffu16; 8 * ped_stride];
        let mut ped_pools = vec![0u64; ped_stride * 2];
        let mut comp46_pool = vec![0u8; 2 * 0xe00];
        let mut comp47_pool = vec![0u8; 3 * 0x900];

        let reg_stride = 0x10usize;
        let seat_comp_slot = 0x07usize;
        let mut reg_map = vec![0xffffu16; 8 * reg_stride];
        let mut reg_pools = vec![0u64; reg_stride * 2];
        let mut seat_comp_pool = vec![0u8; 2 * 0x100];

        unsafe {
            ped_storage[ped_idx * 0x100 + 0x30] = ENTITY_TYPE_PED;
            write_u32(&mut ped_storage, ped_idx * 0x100 + 0x9c, ped_handle);
            ped_flags[ped_idx] = 0x8000_0000 | (ped_handle & 0x07fe_0000);

            ped_storage[other_ped_idx * 0x100 + 0x30] = ENTITY_TYPE_PED;
            write_u32(
                &mut ped_storage,
                other_ped_idx * 0x100 + 0x9c,
                other_ped_handle,
            );
            ped_flags[other_ped_idx] = 0x8000_0000 | (other_ped_handle & 0x07fe_0000);

            non_ped[0x30] = ENTITY_TYPE_VEHICLE;
            write_u32(&mut non_ped, 0x9c, ped_handle);

            veh.0[0x30] = ENTITY_TYPE_VEHICLE;
            write_u32(&mut veh.0, 0x9c, veh_handle);

            // Wire `CPed::ms_pPool` (`0x0abb_6918`).
            write_u64(&mut ped_pool, 0x00, ped_storage_ptr);
            write_u32(&mut ped_pool, 0x08, 0x100);
            write_u64(&mut ped_pool, 0x28, ped_flags.as_ptr() as u64);
            write_u32(&mut ped_pool, 0x30, 0x8000_0000);
            write_u64(&mut arena, PED_POOL, ped_pool.as_ptr() as u64);

            // Wire `CPed` ECS components `0x46` and `0x47` for `ped_idx`.
            write_u32(&mut arena, PED_COMP_STRIDE, ped_stride as u32);
            write_u64(&mut arena, PED_COMP_MAP, ped_map.as_ptr() as u64);
            write_u64(&mut arena, PED_COMP_POOLS, ped_pools.as_ptr() as u64);
            ped_map[ped_idx * ped_stride + PED_COMP_VEH_ALT] = 1;
            ped_pools[PED_COMP_VEH_ALT * 2] = comp46_pool.as_ptr() as u64;
            ped_pools[PED_COMP_VEH_ALT * 2 + 1] = 0xe00;
            ped_map[ped_idx * ped_stride + PED_COMP_VEHICLE] = 2;
            ped_pools[PED_COMP_VEHICLE * 2] = comp47_pool.as_ptr() as u64;
            ped_pools[PED_COMP_VEHICLE * 2 + 1] = 0x900;

            // Wire `GLOBAL_COMP_REGISTRY` type 2 (`CVehicle`) `CSeatComponent` (`+0x77`).
            let reg_off = GLOBAL_COMP_REGISTRY + 2 * GLOBAL_COMP_REG_STRIDE;
            write_u32(&mut arena, reg_off + 0x14, reg_stride as u32);
            arena[reg_off + VEH_SEAT_COMP_SLOT_OFF] = seat_comp_slot as u8;
            write_u64(&mut arena, reg_off + 0x20, reg_map.as_ptr() as u64);
            write_u64(&mut arena, reg_off + 0x30, reg_pools.as_ptr() as u64);
            reg_map[veh_idx * reg_stride + seat_comp_slot] = 1;
            reg_pools[seat_comp_slot * 2] = seat_comp_pool.as_ptr() as u64;
            reg_pools[seat_comp_slot * 2 + 1] = 0x100;

            let non_ped_ptr = non_ped.as_ptr() as u64;
            let c46_off = 0xe00;
            let c47_off = 2 * 0x900;
            let seat_mgr_off = 0x100 + 0x40;

            // 1. Null / non-ped / on-foot -> None.
            assert_eq!(vehicle_seat_for_player(base, 0), VehicleSeat::None);
            assert_eq!(
                vehicle_seat_for_player(base, non_ped_ptr),
                VehicleSeat::None
            );
            assert_eq!(vehicle_seat_for_player(base, player_ptr), VehicleSeat::None);

            // 2. Seated in `CVehicle` (no model info yet) via `comp47` + `CSeatManager` -> Driver.
            write_u32(&mut comp47_pool, c47_off + 0x10, PED_IN_VEHICLE_BIT);
            write_u64(&mut comp47_pool, c47_off + 0x898, veh_ptr);
            seat_comp_pool[seat_mgr_off] = 1;
            write_u32(&mut seat_comp_pool, seat_mgr_off + 0x44 + 4, ped_handle);
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Driver
            );

            // 2b. Wire `CVehicleModelInfo`: ground/water/rail types keep `Driver`; Plane(1)/Heli(5)/Blimp(6) -> `AircraftPilot`.
            write_u64(&mut veh.0, 0x20, model_info_ptr);
            model_info.0[0x99] = MODEL_TYPE_VEHICLE;
            for non_air in [0u32, 2, 7, 8, 9, 10, 11, 12] {
                write_u32(&mut model_info.0, VEH_MODEL_TYPE_OFF as usize, non_air);
                assert_eq!(
                    vehicle_seat_for_player(base, player_ptr),
                    if non_air == 8 {
                        VehicleSeat::Bicycle
                    } else {
                        VehicleSeat::Driver
                    },
                    "Unexpected seat for eVehicleType {non_air}"
                );
            }
            for air in [1u32, 5, 6] {
                write_u32(&mut model_info.0, VEH_MODEL_TYPE_OFF as usize, air);
                assert_eq!(
                    vehicle_seat_for_player(base, player_ptr),
                    VehicleSeat::AircraftPilot,
                    "aircraft eVehicleType {air} should return AircraftPilot"
                );
            }
            // Wrong `MI_TYPE` at `+0x99` must not misclassify as aircraft.
            model_info.0[0x99] = 1;
            write_u32(&mut model_info.0, VEH_MODEL_TYPE_OFF as usize, 1);
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Driver
            );
            model_info.0[0x99] = MODEL_TYPE_VEHICLE;

            // 3. Different ped in driver seat (even in an aircraft) -> Passenger.
            write_u32(
                &mut seat_comp_pool,
                seat_mgr_off + 0x44 + 4,
                other_ped_handle,
            );
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Passenger
            );
            write_u32(&mut model_info.0, VEH_MODEL_TYPE_OFF as usize, 0);

            // 4. Empty / invalid driver seat while seated in vehicle -> Passenger.
            write_u32(
                &mut seat_comp_pool,
                seat_mgr_off + 0x44 + 4,
                INVALID_HANDLE_IDX,
            );
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Passenger
            );
            seat_comp_pool[seat_mgr_off] = 0xff;
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Passenger
            );

            // 5. Exited vehicle (`m_pLastVehicle` retained at `+0x898`, bit `0x20` cleared) -> None even if `seat_mgr` matches.
            seat_comp_pool[seat_mgr_off] = 1;
            write_u32(&mut seat_comp_pool, seat_mgr_off + 0x44 + 4, ped_handle);
            write_u32(&mut comp47_pool, c47_off + 0x10, 0x2000);
            assert_eq!(vehicle_seat_for_player(base, player_ptr), VehicleSeat::None);

            // 6. Fallback: `comp46` (`+0xdb2 & 1`, `+0xda0`) + `ENTITY_POOL_PED` when `PED_POOL` is null -> Driver.
            write_u32(&mut comp47_pool, c47_off + 0x10, 0);
            comp46_pool[c46_off + 0xdb2] = 1;
            write_u64(&mut comp46_pool, c46_off + 0xda0, veh_ptr);
            write_u64(&mut arena, PED_POOL, 0);
            write_u64(&mut arena, ENTITY_POOL_PED, ped_pool.as_ptr() as u64);
            assert_eq!(
                vehicle_seat_for_player(base, player_ptr),
                VehicleSeat::Driver
            );
        }
    }
}
