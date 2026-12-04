//! The overlay menu's Cheats tab (`VICTORY_CHEATS`, off by default;
//! `victory_gpu::overlay::feed`): story-mode cheats made by the game's own
//! functions, on the game's own update, only when the user clicks.
//!
//! Every game function and global offset used here is byte-verified at load
//! against the retail build (`CHECKS`, via `victory_loader::same_code`): if a
//! function's bytes differ on another build, only the cheats that depend on it
//! are refused cleanly.

use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

use victory_gpu::overlay::feed::{self, Cheat, ClothingCatalog, ClothingEntry, Outcome, VehicleEntry, WeatherEntry};

use crate::title_settings::peek;

/// `[+0xab56e38]`: the player's ped.
const PLAYER_PED: usize = 0xab5_6e38;
/// `[+0xab760c8]`: the player's (current) vehicle.
const PLAYER_VEHICLE: usize = 0xab7_60c8;
/// The id of an entity, in it.
const ENTITY_ID: usize = 0x9c;
/// Entity fixed/frozen flag byte (`bit 0 = frozen`, verified in `0x1407ecdc0`).
const ENTITY_FROZEN_BYTE: usize = 0xe8;
/// The task queue the game's cheats go to.
const PHASE: i32 = 4;

/// `+0x2e5b80(phase, closure)`: runs the closure on the game's task queue
/// `phase` (at once when the thread has no queues, or is in that phase).
const RUN_IN_PHASE: usize = 0x2e_5b80;
/// `+0xab56e40[phase]`: fallback phase table.
const PHASE_FALLBACK: usize = 0xab5_6e40;
/// Closure copy helper for a 4-byte capture.
const COPY_U32: usize = 0x13b_41f0;
/// Closure copy helper for a 12-byte capture (`ClothingItemId`).
const COPY_12_BYTES: usize = 0x0ac_0700;
/// `ret`.
const NOTHING: usize = 0x4380;

// Health / Wanted / Repair
const HEAL_GUARD: usize = 0x4e3_fa30;
const REFILL_HEALTH: usize = 0x2b8_3c90;
const HEALTH_OF: usize = 0x1a5_96c0;
const SET_WANTED: usize = 0x236_7480;
const WANTED_UP: usize = 0x236_7300;
const WANTED_DOWN: usize = 0x236_7cb0;
const WANTED_OF: usize = 0x4f6_8b80;
const WANTED_LEVEL: usize = 0x5f2c;
const REPAIR_VEHICLE: usize = 0x1d1_b1c0;
const VEHICLE_PARTS: usize = 0x505_72a0;
const REPAIR_PART: usize = 0x3d2_e580;

// Weather
const NEXT_WEATHER: usize = 0x237_20a0;
const WEATHER_SET_IMMEDIATE: usize = 0x237_1e60;
const WEATHER_FIND_BY_HASH: usize = 0x1cd_5210;
const WEATHER_COUNT: usize = 0xab4_5e80;
const WEATHER_TABLE: usize = 0xab4_5eb8;
const WEATHER_FROM: usize = 0xab4_6190;
const WEATHER_TO: usize = 0xab4_6194;
const WEATHER_LOCKED: usize = 0xab4_61ac;

// Clock / Time
/// The weather types' list: its count (the first dword) is what "next weather" divides
/// by (`div dword [rip+...]` at +0x31 of it, the same address it loads into r11); 0 while
/// the game loads, when stepping would divide by zero (seen 2026-12-03).
const WEATHER_TYPES: usize = 0xab4_5e80;
/// `+0x30139e0(hours, minutes, seconds)`: the clock moved on to that time
/// (a day later when it is earlier than now), then set (`+0x1ab9b20`, its
/// thunk `+0x3013920`). Scripts reach it through `+0x3cde620`.
const ADVANCE_CLOCK: usize = 0x301_39e0;
const SET_CLOCK_EXACT: usize = 0x1ab_9b20;
const CLOCK_UPDATE: usize = 0x151_20b0;
const CLOCK_TIME: usize = 0xab5_cdd0;
const CLOCK_PAUSED: usize = 0x7f0_28ea;

// Vehicle metadata, localization, spawning & seating
const SPAWN_VEHICLE_CHEAT: usize = 0x301_1d30;
/// The ped spawn (the multiplayer mod's test; the chain was read from the running
/// game's code, `docs/multiplayer-code-notes.md`, and is unverified until a log
/// shows it working).
///
/// `+0xdc3fb0(model index, &position, brain or null, &request, flag) -> ped`: creates
/// the ped (`+0x24a5cf0`), sets it up at the position and returns it (null: not made).
const SPAWN_PED: usize = 0xdc_3fb0;
/// The model's "variation descriptor" (12 bytes), prepared as the game's player creation does it
/// before its spawn: `+0x5b56080(&desc, index, 0)`; then `+0x5b56120(index, 0)` gives the model's
/// first variation record (null: none), and with it `+0x75e940(&desc, index, record[0])` makes
/// the descriptor proper; then `+0x5bafa20(&buf, index, &desc, 1)`. The spawn takes the
/// descriptor as its second argument (the player builder's fourth), where the first versions
/// passed a *position*: the game then used the position's bytes as a key into a table, got -1
/// and crashed reading through it (2026-12-02, at `+0x3e22fff`). The position goes only in the
/// request's matrix.
const VARIATION_DESC: usize = 0x5b5_6080;
const VARIATION_LOOKUP: usize = 0x5b5_6120;
const VARIATION_KEY: usize = 0x75_e940;
const VARIATION_REQUEST: usize = 0x5ba_fa20;
/// Whether a model's variation (its descriptor) has its assets in: `+0x32ac60(model, &desc, 0)`;
/// the game's ped creation from a request (`+0x3b6a750`) asks it before it asks for them.
const VARIATION_READY: usize = 0x32_ac60;
/// Whether a model is loaded: `+0x4f16110(model)` (its entry in the game's map of requested models
/// at `+0x74fc280` and that entry's asset in); `VARIATION_READY` asks it first.
const MODEL_LOADED: usize = 0x4f1_6110;
/// The release of a variation request (`+0x5da07d0(&request)`): the player's creation calls it
/// right after its spawn. Requests never released hold their variation instances (`+0x2364b20`
/// counts them against a budget), which is the suspect for variations that never load again.
const VARIATION_RELEASE: usize = 0x5da_07d0;

/// `+0x52ae150(ped, &world position (four floats), update, flag, stack byte)`: the game's own
/// "put a ped here": cuts the position into the ped's cell (ped+0x70), tells the world the ped
/// moved. Its player creation calls it as `(ped, &position, 1, 1, 0)`.
const PUT_PED: usize = 0x52a_e150;
/// `[+0xabb6918]`: the ped pool: +0 the storage, +8 the element size, +0xc the capacity (u32 each).
const PED_POOL: usize = 0xabb_6918;
/// How near a pedestrian has to be to be taken (metres), and how often it is put back.
const PULL_RANGE_M: f32 = 30.0;
const PULL_EVERY_MS: u64 = 100;
/// The closure capture of a pull's re-placement (no cheat's code).
const PULL_TICK: u32 = 0xffff_fffd;
/// The closure capture of the multiplayer world sync's turn ([`world_tick`]).
const WORLD_TICK: u32 = 0xffff_fffc;
/// The closure capture of the multiplayer car sync's turn ([`car_tick`]).
const CAR_TICK: u32 = 0xffff_fffb;
/// How far (metres) a remote car's height may be from its sender's before it is put at theirs.
const CAR_HEIGHT_SLACK_M: f32 = 1.5;
/// Every update of the game's (a remote car is placed each frame, predicted between reads).
const CAR_EVERY_MS: u64 = 0;
const WORLD_EVERY_MS: u64 = 250;

/// `+0x24a6520(model index, &position, &request) -> ped`: the game's complete ped spawn (what its
/// player creation calls): it makes the ped's "intelligence" object from its own pool, calls
/// [`SPAWN_PED`] with it, then `+0x104bc70` finishes the ped (and makes it the player only for
/// a request whose flag byte, request+9, has bit 1 set and bit 0 clear: ours is 0). The first
/// try called [`SPAWN_PED`] alone with no such object: the ped was made and placed but never
/// drawn (its +0x28 stayed empty, where 66 of 70 pedestrians have a pointer; 2026-12-02).
const PED_SPAWN_FULL: usize = 0x24a_6520;
const PED_FINISH: usize = 0x104_bc70;
/// `+0x5f30e0(model index) -> bool`: bit 3 of the model info's flag byte (what the game's own
/// population wrapper asks first; the player's model has it clear, so it is only logged).
const MODEL_READY: usize = 0x5f_30e0;
/// The request's default initialisers, as the game's player builder (`+0x2363a00`)
/// calls them: at request+0x54, request+0x84, and the request itself.
const REQUEST_INIT_54: usize = 0x51e_87f0;
const REQUEST_INIT_84: usize = 0x55f_ef0;
const REQUEST_INIT: usize = 0x87_f790;
/// `[+0xabbeef0]`: the game's configuration; `[[+0x20]+0x390]` is the first main
/// character's model hash (the second's is +0x3a0), what its player creation passes.
const CONFIG_ROOT: usize = 0xabb_eef0;
/// The cell the world is cut into (metres), as the ped's own position is kept.
const CELL_M: f32 = 32.0;
/// How far in front of the player the test ped is made (metres).
const TEST_PED_AHEAD: f32 = 4.0;
/// At most this many test peds a run (each takes a slot of the ped pool).
const TEST_PEDS_MAX: u32 = 40;

/// `+0x3011d30(model hash)`: the dormant cheats' vehicle spawner (cheats
/// 7-15 of the table at `+0x63b6d10` call it with a 64-bit model hash). It
/// looks the model up ([`MODEL_LOOKUP`]), asks for it to be loaded at once
/// (`+0x3b25440`) and, when the pool [`SPAWN_POOL`] has more than 4 free
/// slots and the model is loaded, has the vehicle made (`+0x7920b0`) 10 m
/// in front of the player (the ped's forward vector, +0x50, times 10) and
/// 2 m up. It starts with the cheats' per-frame notice `+0x30119a0` (an
/// interface of `[+0xa922f98]`, its vtable +0x30 then +0x180, at most once
/// a frame; what it records was not traced).
const SPAWN_VEHICLE: usize = 0x301_1d30;
/// `+0x0bf810(hash, &index, 0)`: the model registry's lookup (the hash map
/// at `+0x76d5cd0`): the model index (low 22 bits; all ones: none) and the
/// model's info (`+0x4e929d0`), or null.
const MODEL_LOOKUP: usize = 0x0b_f810;
/// `+0x3b25440(&request, model index)`: asks for a model to be loaded (the request is a 16-bit
/// handle the caller keeps); `+0x51e7ff0(&request)`: whether it is loaded now (what the
/// spawner's `+0x3b254c0` jumps to); `+0x52d56f0(&request)`: lets it go.
const MODEL_REQUEST: usize = 0x3b2_5440;
const MODEL_REQUEST_READY: usize = 0x51e_7ff0;
const MODEL_REQUEST_RELEASE: usize = 0x52d_56f0;
/// `+0x46f3d00(&{ped, vehicle, seat u32})`: puts a ped straight into a seat (looks up the
/// ped's component by its id, then `+0x1628870(component, vehicle, seat, 0x400000010, -1.0)`,
/// the seat function its 8 callers share; it sets the player's vehicle when it is the player).
const WARP_INTO_SEAT: usize = 0x46f_3d00;
const SET_IN_SEAT: usize = 0x162_8870;
/// `+0x9ea7e0(entity, 0)`: the game removes the entity (queued for its next update).
const DELETE_ENTITY: usize = 0x9e_a7e0;
/// The cheat spawner's last vehicle (an entity id; low 17 bits all set: none): the spawner removes
/// it before it makes the next (its own code, compared with [`SPAWN_VEHICLE`]'s).
const CHEAT_VEHICLE_ID: usize = 0x6a9_3230;
/// `+0x78f400(ped, vehicle, seat, flags, f32)`: puts any ped in a seat (its seat component made
/// first by `+0x1b61240` when it has none), as the game's own commands do (9 callers).
const SEAT_PED: usize = 0x78_f400;
const SEAT_COMPONENT: usize = 0x1b6_1240;
/// The warp's flags (`+0x46f3d00`): straight into the seat.
const SEAT_WARP_FLAGS: u64 = 0x4_0000_0010;
/// The table `+0x4dd7540` finds a ped's seat component in (read from the running game,
/// 2026-12-04): `+0xc` the row size (u32), `+0x18` the rows (u16 slots; column 0x47), `+0x28`
/// the storage (`+0x470` the components, `+0x478` their size). Only archetype 3 has the column.
const SEAT_TABLE: usize = 0xabb_eec0;
const SEAT_COLUMN: usize = 0x47;
/// In a seat component: flags (`+0x10`, 0x20: in a vehicle), the vehicle sat in (`+0x898`), the
/// vehicle driven (`+0x8a8`, only the driver's), the seat plus one (`+0x9b8`).
const SEAT_FLAGS: usize = 0x10;
const SEAT_VEHICLE: usize = 0x898;
const SEAT_DRIVEN: usize = 0x8a8;
const SEAT_INDEX_1: usize = 0x9b8;

/// A ped's seat component, as `+0x4dd7540` finds it (0: none).
fn seat_component(base: usize, ped: usize) -> usize {
    let Some(id) = peek(ped + ENTITY_ID, 4).map(|v| v as usize) else { return 0 };
    if id & 0x3e_0000 != 0x6_0000 {
        return 0;
    }
    let (Some(row), Some(rows), Some(storage)) = (peek(base + SEAT_TABLE + 0xc, 4), peek(base + SEAT_TABLE + 0x18, 8), peek(base + SEAT_TABLE + 0x28, 8)) else { return 0 };
    let Some(slot) = peek(rows as usize + ((id & 0x1ffff) * row as usize + SEAT_COLUMN) * 2, 2) else { return 0 };
    if slot == 0xffff || storage == 0 {
        return 0;
    }
    let (Some(first), Some(size)) = (peek(storage as usize + SEAT_COLUMN * 16, 8), peek(storage as usize + SEAT_COLUMN * 16 + 8, 8)) else { return 0 };
    first as usize + slot as usize * size as usize
}

/// Where the local player sits: (driving, seat), when in a vehicle.
pub(crate) fn local_seat(base: usize) -> Option<(bool, u32)> {
    let player = peek(base + PLAYER_PED, 8)? as usize;
    let vehicle = peek(base + PLAYER_VEHICLE, 8)? as usize;
    let c = seat_component(base, player);
    if c == 0 || vehicle == 0 || peek(c + SEAT_FLAGS, 8)? & 0x20 == 0 {
        return None;
    }
    let driving = peek(c + SEAT_DRIVEN, 8) == Some(vehicle as u64);
    let seat = (peek(c + SEAT_INDEX_1, 4)? as u32).wrapping_sub(1);
    Some((driving, seat))
}

/// Seats found missing in a vehicle (the seating put the ped beside it): (vehicle, seat).
/// (Forgotten after 20 s: a seat someone left, or a slot reused by another vehicle.)
static BAD_SEATS: std::sync::Mutex<Vec<(usize, u32, u64)>> = std::sync::Mutex::new(Vec::new());

fn seat_bad(vehicle: usize, seat: u32) -> bool {
    let now = millis_since_start();
    let mut bad = BAD_SEATS.lock().unwrap_or_else(|e| e.into_inner());
    bad.retain(|b| now.saturating_sub(b.2) < 20_000);
    bad.iter().any(|b| b.0 == vehicle && b.1 == seat)
}

/// How near (metres) a car of a remote driver's model must be to be taken as theirs.
const ADOPT_CAR_M: f32 = 3.5;

/// How long a walking stand-in keeps walking after its speed drops (ms).
const WALK_HOLD_MS: u64 = 600;

/// The highest seat number tried.
const SEAT_MAX: u32 = 9;
/// A model index that names no model.
const NO_MODEL: u32 = 0x3f_ffff;
const SPAWN_POOL: usize = 0xabb_e8c8;
const VEHMETA_CHECK_SPAWNABLE: usize = 0x00c_6700;
const VEHMETA_STORE: usize = 0xa92_2f30;
const METADATA_POOL_BASE: usize = 0xab8_3ec0;
const TEXT_GET_LOCALIZED: usize = 0x10f_bf80;
const VEHFACTORY_QUEUE_SPAWN: usize = 0x079_20b0;
const STREAMING_REQUEST_LOAD: usize = 0x3b2_5440;
const STREAMING_IS_LOADED: usize = 0x3b2_54c0;
const STREAMING_RELEASE_REQ: usize = 0x52d_56f0;
const SPAWN_DESC_INIT: usize = 0x528_5ab0;
const SPAWN_DESC_CLEANUP1: usize = 0x528_58d0;
const SPAWN_DESC_CLEANUP2: usize = 0x522_4170;
const GET_GROUND_Z: usize = 0x0fd_ba70;
const PLAYER_WORLD_POS: usize = 0x4f9_3c60;
const WARP_PED_INTO_VEHICLE: usize = 0x4c0_3280;
const ENTITY_DELETE_DEFERRED: usize = 0x09e_a7e0;
const RESOLVE_ENTITY_ID: usize = 0x4dd_0bd0;

// Live Clothing / Wardrobe
const PED_CLOTHING_BUCKET: usize = 0x279_9490;
const PED_GENDER_COMPONENT: usize = 0x4e5_9150;
const CLOTHING_BUILD_ID: usize = 0x1a6_78a0;
const CLOTHING_IS_LOADED: usize = 0x036_9730;
const CLOTHING_STREAM_ASYNC: usize = 0x07a_0e80;
const CLOTHING_EQUIP: usize = 0x19e_4e60;
const CLOTHING_REMOVE_ITEM: usize = 0x19e_50c0;
const CLOTHING_REMOVE_OUTFIT: usize = 0x27a_b790;
const OUTFIT_STORE_GET: usize = 0x3e4_ade0;
const CLOTHING_STORE_GET: usize = 0x026_a9e0;
const CLOTHING_GET_CATEGORY: usize = 0x3e4_ada0;
const OUTFIT_STORE: usize = 0xab5_6730;
const CLOTHING_STORE: usize = 0xab5_66c0;
const ITEM_DATABASE: usize = 0xabb_75a0;
const WARDROBE_CATALOG_DB: usize = 0xabb_8e50;
const ITEMDB_UI_LOOKUP: usize = 0x369_dd00;
const ITEMDB_ITEM_LOOKUP: usize = 0x0b1_ed80;
const ITEMDB_BUNDLE_LOOKUP: usize = 0x19a_2fd0;
const CATALOG_GET_CATEGORIES: usize = 0x3e9_b500;
/// Wardrobe catalog root keys in `WARDROBE_CATALOG_DB` (verified in `FUN_142772770`).
const CATALOG_ROOT_MALE: u32 = 0x78a1_6518;
const CATALOG_ROOT_FEMALE: u32 = 0x18a9_3c8a;
/// `CItemDatabase` UI label group types (verified in `FUN_14369dd00`).
const ITEMDB_LABEL_PREFERRED_NAME: u32 = 0x00dc_a6e6;
const ITEMDB_LABEL_NAME: u32 = 0x7318_6832;

// Cash rewards
const PLAYER_INVENTORY: usize = 0x2ed_e700;
const CASH_IN: usize = 0x2ee_6510;
const CASH_ITEM: u32 = 0x7c40_7083;
const CASH_AREAS: [u32; 2] = [0x96f2_de61, 0x545a_a73a];
const GRANT_REWARD: usize = 0x1bd_fa40;
const REWARD_REQUEST: usize = 0x670_ed20;
const REWARD_REASON: u32 = 0x43b7_248b;
const REWARD_PACKAGES: usize = 0xabb_81f8;
const NO_TRANSACTION: usize = 0xab3_cd80;
const CASH_TARGET: i64 = 100_000;
const CASH_MAX_GRANTS: i64 = 20;

/// Periodic tick interval for active toggle cheats (God mode, Never wanted, Vehicle god mode).
const TICK_EVERY: Duration = Duration::from_millis(250);
/// Sentinel closure ticket for the periodic tick.
const TICK_SENTINEL: u32 = 0xffff_fffe;

/// Fallback cheat vehicle hashes (the 8 dormant game cheat vehicles).
const FALLBACK_VEHICLES: [(u64, &str); 8] = [
    (0x1d27_91ce_e56c_976b, "Cheat Vehicle #7"),
    (0x3b9b_283a_5603_d341, "Cheat Vehicle #8"),
    (0x4e86_41a5_68ee_2d15, "Cheat Vehicle #9"),
    (0x71c4_65a1_4056_5342, "Cheat Vehicle #10"),
    (0xc39f_87f8_ecbd_a3fb, "Cheat Vehicle #11"),
    (0x76e8_a9ba_e0c0_7d92, "Cheat Vehicle #13"),
    (0x53b4_cee6_bf57_a0ac, "Cheat Vehicle #14"),
    (0x10d3_23d5_55ac_74db, "Cheat Vehicle #15"),
];

/// Code of the game's, compared at load: what, where, the bytes (hex).
struct Check {
    what: &'static str,
    at: usize,
    hex: &'static str,
}

const CHECKS: [Check; 88] = [
    // Task queue & closure helpers
    Check {
        what: "task queue",
        at: RUN_IN_PHASE,
        hex: "41565657534883ec484889d78b059a2fb20665488b14255800000089ce488b04c280b808000000007505e8e55d2f0565488b042558000000488b08488b810014",
    },
    Check { what: "closure copy", at: COPY_U32, hex: "4885c974048b028901c3" },
    Check { what: "copy 12 bytes", at: COPY_12_BYTES, hex: "4885c9740c8b4208894108488b02488901c3" },
    Check { what: "empty function", at: NOTHING, hex: "c3" },
    // Player ped global
    Check {
        what: "player ped",
        at: 0x301_19a0,
        hex: "4883ec28488b058d54b4074885c074264883782000741f8b05cf1d93073b05150fef047411e8060b32008b05bc1d93078905020fef044883c428c3",
    },
    // Health
    Check {
        what: "heal cheat",
        at: 0x301_19e0,
        hex: "5657534883ec20488b354a54b4074885f6740f8b8e9c000000e832e0e20184c074084883c4205b5f5ec3",
    },
    Check { what: "heal guard", at: HEAL_GUARD, hex: "564883ec20e84681f7ff4885c0750e4885c00f95c020c84883c4205ec3488b48204889c6e80700000089c14889f0ebdf" },
    Check { what: "health refill", at: REFILL_HEALTH, hex: "4883ec2831d2e8255aedfe4885c0740c4889c14883c428e9046bcefe904883c428c3" },
    Check {
        what: "health component",
        at: HEALTH_OF,
        hex: "56534883ec284889ce8b899c00000089d380f301e867ff5e034885c00f95c108d974184885c0740f488b4020488b40684883c4285b5ec331c0ebf5488b0d2ed70f094889f2e8f6840000ebd7",
    },
    Check { what: "health values", at: 0x186_a7b0, hex: "41565657534883ec48c5f8297c2430c5f829742420c5fa107138c5fa1079404889cee8a91c07ff48" },
    // Wanted
    Check { what: "set wanted level", at: SET_WANTED, hex: "4157415641554154565755534881ecd80100004889ce85d20f84f90000004885f60f84700200008b9e9c000000408aac" },
    Check {
        what: "raise wanted level",
        at: WANTED_UP,
        hex: "4157415641554154565755534883ec584885c90f84540100004889cf8b899c000000e85918c0024885c00f843d0100008b982c5f00004889f931d2e83040f8fd",
    },
    Check { what: "lower wanted level", at: WANTED_DOWN, hex: "4157415641554154565755534883ec584885c90f843e0100004889cf8b899c000000e8a90ec0024885c00f8427010000" },
    Check {
        what: "wanted component",
        at: WANTED_OF,
        hex: "89c82500003e003d00000600753a81e1ffff01000faf0d3163c505488b053663c50583c14a0fb70448483dffff00007417488b0d3063c505480faf81a8040000480381a0040000c331c0c3",
    },
    // Vehicle repair
    Check {
        what: "vehicle repair cheat",
        at: 0x301_1a91,
        hex: "488b3d3046b6074885ff74444889f9e81b97d0fe8b8f9c000000e8f05704024885c0742c8b88c40000004885c97421488bb8c800000048c1e102488d1c894889f9e8a9cad1004883c7144883c3ec75ee",
    },
    Check { what: "vehicle repair", at: REPAIR_VEHICLE, hex: "564883ec204889ce8b899c000000e86de432034885c074084889c1e8e0911d044889f14883c4205ee973a7e403" },
    Check {
        what: "vehicle parts",
        at: VEHICLE_PARTS,
        hex: "89c82500003e003d00000400753a81e1ffff01000faf0d296db605488b052e6db60583c1120fb70448483dffff00007417488b0d286db605480faf812801000048038120010000c331c0c3",
    },
    Check { what: "part repair", at: REPAIR_PART, hex: "c5fa1009e9f7c331fc" },
    // Weather
    Check {
        what: "next weather",
        at: NEXT_WEATHER,
        hex: "565753c5fa1005ed407d08c5fa100d294ec50331c04c8d1dc43d7d08c5f82ec80f96c031d231ff418b848310030000ffc0f735a93d7d08448b151e417d088b353c3e7d084189d18d4eff4589d0428d040131d2f7f64863c2420fb69418a40000004139d175114963d8420fb6941ba40000004139d1746041ffc031d2ffc74489c0f7f64189d039f776c331c0c5f82ec80f97c031d231ff4129c24101f24489d0f7f64189d031c04963d8420fb6941ba40000004139d1741341ffc0ffc04139f0440f44c739f076df4963d84401c131d289c8f7f64863c24489057e407d08420fb68418a4000000890503407d08420fb6841ba40000008905f83f7d085b5f5ec3",
    },
    Check {
        what: "set weather immediate",
        at: WEATHER_SET_IMMEDIATE,
        hex: "56574883ec28390d14407d08764f89d689cfe8c9eaffff89f289f9c70543437d080000000083e202d1eae851e8a1ffc5f057c9b9ffffffff41b001893def427d08893ded427d08893d1f437d08e8feefffff4080e601408835ef427d084883c4285f5ec3",
    },
    Check {
        what: "weather table",
        at: WEATHER_FIND_BY_HASH,
        hex: "8b05be0ce7084885c0741d488b15b60ce7084531c042390cc27505428b4cc20449ffc04c39c075ed8b15420ce708b8ffffffff4885d2741b4c8b0d690ce7084531c0413909740d49ffc04983c1384c39c275efc34489c0c3",
    },
    // Clock
    Check {
        what: "advance clock",
        at: ADVANCE_CLOCK,
        hex: "4156565755534883ec304489c689d789cb4c8d7424204c89f189da4189f84189f1e8ba7dea01488d0dc393b407e87e7eea014c89f189c5e8747eea0139e87d11488d0d9993b407ba01000000e87f96190289d989fa4189f0e8e3feffff904883c4305b5d5f5e415ec3",
    },
    Check { what: "set clock thunk", at: 0x301_3920, hex: "e9fb61aafe" },
    Check {
        what: "set clock",
        at: SET_CLOCK_EXACT,
        hex: "5657534883ec50c5fc100591320a094589c14189d089ca488d742430488d0d8d320a09488d3d76320a09c5fc1106c744242000000000c5f877e8c21b4003c605",
    },
    Check {
        what: "clock update",
        at: CLOCK_UPDATE,
        hex: "565755534883ec58c5f8297c2440c5f829742430c60565dfdc0700e8200e0eff488d0de9ac6409bab207000089c6e8ddfce30389c32b0509089f06c5fa2ac0c5fa593d197dc404890593888607e89e23b2ff89c789c0803dd3c16a0900891de1079f06c4e1f22af0c5c259c6c5fa1105940505077539e87595a60384c07530803dabc16a09007527e85317b00184c07512833d94079f06017409803d99079f06017521",
    },
    // Vehicle spawning, metadata, ground Z, warp into vehicle, entity delete
    Check {
        what: "vehicle spawner",
        at: SPAWN_VEHICLE_CHEAT,
        hex: "564881ece0070000c5f829b424d0070000488d74242c4531c04889f2c706ffff3f00e8b9da0afd8b06f7d0a9ffff3f000f8420020000e835fcffff8b0dbf14a803e85aeedb014885c074144889c131d2e85b8a9dfd810da114a803ffff0100488b0532cbba078b480c2b481083f9050f82e10100008b54242c488d7424284889f1e88a36b1004889f1e80237b10084c00f84b6010000488b056b50b407",
    },
    Check {
        what: "model lookup",
        at: MODEL_LOOKUP,
        hex: "565755534885c9744b448b15b46461074d85d2743f4989d14889c831d249f7f24c8d1599646107486bd258428b44120c4885c0741f4a8d54120848c1e0034c8b",
    },
    Check {
        what: "vehicle metadata store",
        at: VEHMETA_CHECK_SPAWNABLE,
        hex: "56488b1528c8850a4885d20f94c04885c9410f94c04108c00f85ab000000807a20017506807a2101753e8b42144885c00f8493000000488b52184c8b057fd7ab0a",
    },
    Check {
        what: "localized text",
        at: TEXT_GET_LOCALIZED,
        hex: "4883ec284189d089ca488d4c242048b800000000ffffffff488901e8509da8ff",
    },
    Check {
        what: "vehicle factory spawn",
        at: VEHFACTORY_QUEUE_SPAWN,
        hex: "4881ec88000000c4c17c10014c8d4c2460c4c17c1101c5fc1002488d542440c5fc1102c5fc1001488d4c2420c5fc1101",
    },
    Check {
        what: "streaming request load",
        at: STREAMING_REQUEST_LOAD,
        hex: "564883ec60895424484889cef7d266c7010000f7c2ffff3f00744d488d442450c5f857c04c8d4c244c4c8d057c62fc06",
    },
    Check { what: "streaming is loaded", at: STREAMING_IS_LOADED, hex: "e92b2b6c01" },
    Check {
        what: "streaming release",
        at: STREAMING_RELEASE_REQ,
        hex: "564883ec200fb701a9ff3f000075064883c4205ec34889cee8c3a320fb66c706",
    },
    Check {
        what: "spawn desc init",
        at: SPAWN_DESC_INIT,
        hex: "5657534883ec30c5f82974242031c0c5f857c04889ce880148894108806110fec7411816cf8fe3c7411cffffffffc5f8",
    },
    Check {
        what: "spawn desc cleanup1",
        at: SPAWN_DESC_CLEANUP1,
        hex: "564883ec20488b41404885c0750e48c74140000000004883c4205ec34c8b0048",
    },
    Check { what: "spawn desc cleanup2", at: SPAWN_DESC_CLEANUP2, hex: "4885c90f8507000000c3" },
    Check {
        what: "get ground z",
        at: GET_GROUND_Z,
        hex: "41565657534881ec080e0000c578298424f00d0000c5f829bc24e00d0000c5f829b424d00d0000c4637921c110c4e339",
    },
    Check {
        what: "player world pos",
        at: PLAYER_WORLD_POS,
        hex: "4883ec38488b05cd31bc054889ca4885c0741bc5f8284070488d4c2420c5f829442420e808fbe2ff904883c438c3",
    },
    Check {
        what: "warp ped into vehicle",
        at: WARP_PED_INTO_VEHICLE,
        hex: "41574156565755534883ec384489cd4589c64889d64989cfe8a3dff5fc4885c00f84d3000000418b9f9c0000004889c7",
    },
    Check {
        what: "delete entity",
        at: ENTITY_DELETE_DEFERRED,
        hex: "564883ec204889ce8b899c000000e84dbb3c044885c07412f00fbaa8a4060000",
    },
    Check {
        what: "resolve entity id",
        at: RESOLVE_ENTITY_ID,
        hex: "89c825ffff01003dffff0100744fba110500004c8d05d6dbde05c4e268f7d149",
    },
    // Live Clothing / Wardrobe
    Check {
        what: "ped clothing bucket",
        at: PED_CLOTHING_BUCKET,
        hex: "564883ec2031d24531c031f6e86f6392fd4885c0740e81b8640200007606a7f6400f95c689f04883c4205ec3",
    },
    Check {
        what: "clothing build id",
        at: CLOTHING_BUILD_ID,
        hex: "565755534883ec284489c58911c741040000000066c7410900034889cec6410bff4489c389d740c0e504408869084489",
    },
    Check {
        what: "clothing is loaded",
        at: CLOTHING_IS_LOADED,
        hex: "56574883ec288339000f84b0000000488d7424204889ca4889f1e821da7d008b",
    },
    Check {
        what: "clothing stream async",
        at: CLOTHING_STREAM_ASYNC,
        hex: "56574883ec784c89c84c8b8c24b80000004889cf488b8c24b00000004889d6488d542450c4c17c10014c8d4c2430c5fc",
    },
    Check {
        what: "clothing equip",
        at: CLOTHING_EQUIP,
        hex: "5657534881ec90000000488bb424d8000000488b8424d00000004c8d5424704c8d5c2450c5fc1006c4c17c1102c5fc10",
    },
    Check {
        what: "clothing remove item",
        at: CLOTHING_REMOVE_ITEM,
        hex: "565755534883ec284489c389d689cde8dc3260ff4885c0742389e94889c7e86d",
    },
    Check {
        what: "clothing remove outfit",
        at: CLOTHING_REMOVE_OUTFIT,
        hex: "5657534883ec2089d689cbe810cc83fe4885c0741f89d94889c7e8a1d96a0244",
    },
    Check { what: "outfit store", at: OUTFIT_STORE_GET, hex: "0fb6c1488d0440c1e0044803053fb9d006c3" },
    Check {
        what: "clothing store",
        at: CLOTHING_STORE_GET,
        hex: "56534883ec2889cb488d0d299c66094889d6e849a1d9ff488b05c2bc8e0a0fb6",
    },
    Check {
        what: "clothing category walk",
        at: CLOTHING_GET_CATEGORY,
        hex: "56534883ec284889ce89d389d14489c2e8fbb121fc4885c074128b481885c9750d8b500485d2740489d9ebe431c9890e",
    },
    Check {
        what: "ped gender component",
        at: PED_GENDER_COMPONENT,
        hex: "89c82500003e003d00000600753a81e1ffff01000faf0d615dd605488b05665dd60583c1120fb70448483dffff000074",
    },
    Check {
        what: "itemdb ui lookup",
        at: ITEMDB_UI_LOOKUP,
        hex: "5657534883ec204889ce4889d14889d7e86b01000089c3e8f40b2afd84c0740b89d9e8a9bac9ff84c07563488b056e9851074885c074570fb790180100004885",
    },
    Check {
        what: "itemdb item lookup",
        at: ITEMDB_ITEM_LOOKUP,
        hex: "56574883ec2889d64889cfe880fbe1ff84c0741389f1e835aa81024885ff0f94c108c17407eb514885ff744c0fb74f60",
    },
    Check {
        what: "itemdb bundle lookup",
        at: ITEMDB_BUNDLE_LOOKUP,
        hex: "564885c97459440fb741784d85c0744f488b49704d89c14889c84d89ca49d1ea4d89d34c89d649c1e30548f7d64e8d5c",
    },
    Check {
        what: "wardrobe catalog db",
        at: CATALOG_GET_CATEGORIES,
        hex: "4157415641554154565755534883ec58488b0539d9d1064885c0751631ff4889f84883c4585b5d5f5e415c415d415e41",
    },
    // Cash reward path
    Check { what: "player inventory", at: PLAYER_INVENTORY, hex: "488b053187c7074885c0740b8b889c000000e959ed5ffd31c0c3" },
    Check { what: "cash count", at: CASH_IN, hex: "564883ec2089d689ca488b0db8c6a307e8aba6fdff4889c189f24883c4205ee90c000000" },
    Check { what: "cash item", at: 0x2ee_6540, hex: "4189d0ba8370407ce9b389c3fd" },
    Check {
        what: "reward grant",
        at: GRANT_REWARD,
        hex: "41565657534883ec284d89ce4c89c74889d64889cbe886643f0384c074154889d9e8fa9754fe4883380074254883780800741e458a0e4889d94889f24989f84180c9024883c4285b5f5e415ee91f0000008b05e9d2f50889064883c4285b5f5e415ec3",
    },
    Check {
        what: "reward transaction",
        at: 0x1bd_fab0,
        hex: "41574156415541545657534881ec80000000c5f82974247044884c242f4889cfc5c857f64889d6498b4008498b480d488944243848894c243d488d0d30f2b204",
    },
    Check {
        what: "reward lookup",
        at: 0x31_2600,
        hex: "4885c9744c440fb741204d85c07442488b49184d89c24d89c14889c849d1e94d6bd97042391418730b49f7d14a8d4418704d01d14d89ca4d85c97fe04d6bc0704c01c14839c87409391075054883c008c331c0c3",
    },
    Check {
        what: "reward request",
        at: 0x332_fe45,
        hex: "488b0dac8388074889c389ea488d05c8ee3d03c5f857c048c744243000000000c74424388b24b743c644243c004889442428896c2440c5fc11442444c744246400000000c5f877e86f27fefc4885c0",
    },
    Check {
        what: "reward package",
        at: 0x1ce_8d10,
        hex: "4157415641554154565755534881ec98010000c5f829b42480010000488d05eddbec084889cf4d89ce4c89c689d548898424880000008b591889d9e870641e018b1085d274244889f1c5f828b424800100004881c4980100005b5d5f5e415c415d415e415fe986ce1c01488b0d77f4ec0889dae8789862fe4885c00f84f80600",
    },
    // The ped spawn chain: the first 48 bytes of each function, read from the running game.
    Check { what: "ped spawn", at: SPAWN_PED, hex: "415741564154565755534883ec604c89ce4d89c64889d389cde802ea0c048b90640200004c89f1e834f182ff84c00f84" },
    Check { what: "model ready", at: MODEL_READY, hex: "4883ec2889c8f7d0a9ffff3f007415e8dcf889048a80840000002408c0e8034883c428c331c0ebf7cccccccccccccccc" },
    Check { what: "ped creation", at: 0x24a_5cf0, hex: "565755534883ec3889c8f7d0a9ffff3f000f84b601000089d54489cf4489c389cee8bacc9e024885c00f849e010000e8" },
    Check { what: "request init 54", at: REQUEST_INIT_54, hex: "564883ec204889ce48c70100000000c74108000003ffe8150000004889f04883c4205ec3cccccccccccccccccccccccc" },
    Check { what: "request init 84", at: REQUEST_INIT_84, hex: "4889c848c70100000000c7410800000000c3cccccccccccccccccccccccccccc488b0148ffa0f0000000cccccccccccc" },
    Check { what: "request init", at: REQUEST_INIT, hex: "41565657534883ec48c5f829742430c5fa100531777405c5fb101511a48d05c5f8280d39008d05c5c857f631db488d7c" },
    Check { what: "ped spawn full", at: PED_SPAWN_FULL, hex: "415741565657534883ec4089cf488b0dc44a50074c89c64889d349b800000000ffffffff488b41203dfeff01000f84ea" },
    Check { what: "ped finish", at: PED_FINISH, hex: "41574156565755534881ecf80000008bb99c0000004889ce4889d389f9e8bed4e0038a8058010000a80174092402d0e8" },
    // The game's own "put a ped here" (what its player creation calls), the first 48 bytes.
    Check { what: "put ped", at: PUT_PED, hex: "4157415641554154565755534883ec58408aac24c00000004889ce4489cb4889d789e83401f681ee000000400f94c108" },
    // The four preparation calls of the game's player creation (+0x26738d0), before its spawn.
    Check { what: "variation desc", at: VARIATION_DESC, hex: "565755534883ec284889cec74108000003ff48c70100000000c641080489d14489c389d5e827c933ff4885c0744b81b8" },
    Check { what: "variation lookup", at: VARIATION_LOOKUP, hex: "564883ec2089d6e8a4c833ff4885c0741e8a889900000080e10780f9067510488b486089f24883c4205ee9919b21fc31" },
    Check { what: "variation key", at: VARIATION_KEY, hex: "564883ec2048b800000000000003ff4489014889ce4889410489d0f7d0a9ffff3f000f94c04585c00f94c108c180f901" },
    Check { what: "variation release", at: VARIATION_RELEASE, hex: "564883ec204889cee8134f53ff4889f14883c4205ee9064f53ffcccccccccccc564883ec3031c9b205e8c29122ff488d" },
    Check { what: "model loaded", at: MODEL_LOADED, hex: "4157415641554154565755534883ec2889cd81e5ffff3f0081fdffff3f000f842f010000488b3d5d615e02e8c09e0dfb" },
    Check { what: "variation ready", at: VARIATION_READY, hex: "41565657534883ec3889c8f7d0a9ffff3f00743d4489c64889d789cbe88fb4be0484c0742c4c8d74242c89da4989f841" },
    Check { what: "variation request", at: VARIATION_REQUEST, hex: "4156565755534883ec708954244866c70100008951044889ce498b0048894108418b400889411031c088411444884915" },
    // The model request the cheat spawner makes and drops at once (so the model never loads
    // there); the multiplayer car sync holds one until it is loaded (read from the running
    // game with the code probe, 2026-12-03).
    Check {
        what: "model request",
        at: MODEL_REQUEST,
        hex: "564883ec60895424484889cef7d266c7010000f7c2ffff3f00744d488d442450c5f857c04c8d4c244c4c8d057c62fc06",
    },
    Check {
        what: "model request ready",
        at: MODEL_REQUEST_READY,
        hex: "564883ec204889cee8e300120084c0740d4889f14883c4205ee99201000031c04883c4205ec3",
    },
    Check {
        what: "model request release",
        at: MODEL_REQUEST_RELEASE,
        hex: "564883ec200fb701a9ff3f000075064883c4205ec34889cee8c3a320fb66c7060000ebeb",
    },
    // Seating a ped in a vehicle (read from the running game, 2026-12-04): the wrapper takes
    // {ped, vehicle, seat} and calls the seat function with the warp's flags.
    Check {
        what: "warp into seat",
        at: WARP_INTO_SEAT,
        hex: "564883ec30488b014889ce8b889c000000e82a386e00488b56084885d20f94c14885c0410f94c04108c8751e448b4610",
    },
    Check {
        what: "set in seat",
        at: SET_IN_SEAT,
        hex: "4157415641554154565755534881ec68030000c57829842450030000c5f829bc2440030000c5f829b42430030000488b",
    },
    // Seating any ped (read from the running game, 2026-12-04): +0x78f400 takes the ped's seat
    // component from +0x1b61240, which adds it to a ped that has none (only the player has one
    // from the start: the warp +0x46f3d00 looks it up and so seats only the player).
    Check {
        what: "seat a ped",
        at: SEAT_PED,
        hex: "565755534883ec48c5f829742430c5fa10b424900000004c89cb4489c54889d74889cee8181e3d014885c00f84b20000",
    },
    Check {
        what: "seat component",
        at: SEAT_COMPONENT,
        hex: "56574883ec488bb99c0000004889ce89f9e8ea6227034885c074074883c4485f5ec389f9e85700000084c07448440fb7",
    },
    // Removing an entity (read from the running game, 2026-12-04): the cheat spawner removes its
    // previous vehicle with it; 86 callers. It marks a vehicle as going and queues the entity's
    // handle for removal on the game's next update.
    Check {
        what: "delete entity",
        at: DELETE_ENTITY,
        hex: "564883ec204889ce8b899c000000e84dbb3c044885c07412f00fbaa8a406000000730731c0e98e000000448b05f75bab",
    },
];

/// The checks every cheat needs (the queue and the player).
const ALWAYS: [&str; 4] = ["task queue", "closure copy", "empty function", "player ped"];

/// The checks of each cheat besides [`ALWAYS`].
fn needs(cheat: Cheat) -> &'static [&'static str] {
    match cheat {
        Cheat::Heal | Cheat::GodMode(_) => &["heal cheat", "heal guard", "health refill", "health component", "health values"],
        Cheat::ClearWanted | Cheat::NeverWanted(_) => &["set wanted level", "wanted component", "raise wanted level"],
        Cheat::WantedUp => &["raise wanted level", "wanted component"],
        Cheat::WantedDown => &["lower wanted level", "wanted component", "raise wanted level"],
        Cheat::RepairVehicle | Cheat::VehicleGodMode(_) => &["vehicle repair cheat", "vehicle repair", "vehicle parts", "part repair"],
        Cheat::FlipVehicle => &["vehicle repair cheat"],
        Cheat::DeleteVehicle => &["vehicle repair cheat", "delete entity", "resolve entity id"],
        Cheat::WarpIntoLastVehicle => &["warp ped into vehicle", "resolve entity id"],
        Cheat::NextWeather => &["next weather"],
        Cheat::SetWeather { .. } => &["set weather immediate", "weather table"],
        Cheat::SetHour(_) | Cheat::SetTime { .. } => &["advance clock", "set clock thunk", "set clock"],
        Cheat::FreezeTime(_) => &["clock update"],
        Cheat::SpawnVehicle { .. } => &[
            "vehicle spawner",
            "model lookup",
            "vehicle factory spawn",
            "streaming request load",
            "streaming is loaded",
            "streaming release",
            "spawn desc init",
            "spawn desc cleanup1",
            "spawn desc cleanup2",
            "get ground z",
            "player world pos",
            "warp ped into vehicle",
        ],
        Cheat::AddCash => &[
            "player inventory",
            "cash count",
            "cash item",
            "reward grant",
            "reward transaction",
            "reward lookup",
            "reward request",
            "reward package",
        ],
        Cheat::PullPed => &["put ped"],
        Cheat::SpawnTestPed => &[
            "variation desc",
            "variation lookup",
            "variation key",
            "variation request",
            "variation ready",
            "model loaded",
            "variation release",
            "ped spawn",
            "ped spawn full",
            "ped finish",
            "model ready",
            "ped creation",
            "request init 54",
            "request init 84",
            "request init",
            "model lookup",
        ],
        Cheat::EquipClothing { .. } => &[
            "ped clothing bucket",
            "clothing build id",
            "clothing is loaded",
            "clothing stream async",
            "clothing equip",
            "copy 12 bytes",
        ],
        Cheat::RemoveClothing { .. } => &["clothing remove item", "clothing remove outfit"],
        Cheat::RefreshCatalogs => &[
            "vehicle metadata store",
            "localized text",
            "weather table",
            "ped clothing bucket",
            "ped gender component",
            "outfit store",
            "clothing store",
            "clothing category walk",
            "itemdb ui lookup",
            "itemdb item lookup",
            "itemdb bundle lookup",
            "wardrobe catalog db",
            "model lookup",
        ],
    }
}

/// `hex` as bytes.
fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// `n` bytes of our own process at `at`, if they can be read.
fn read(at: usize, n: usize) -> Option<Vec<u8>> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut out = vec![0u8; n];
    let mut done = 0usize;
    // SAFETY: the kernel copies at most `n` bytes into `out`, and fails
    // where there is nothing to read.
    let ok = unsafe { ReadProcessMemory(GetCurrentProcess(), at as *const _, out.as_mut_ptr().cast(), n, &mut done) };
    (ok != 0 && done == n).then_some(out)
}

/// Read a null-terminated UTF-8/ASCII C string safely via `ReadProcessMemory`.
fn read_cstr(ptr: usize, max_len: usize) -> Option<String> {
    if ptr == 0 {
        return None;
    }
    // Read in small chunks so we never fail across a page boundary.
    let mut buf = Vec::with_capacity(max_len.min(128));
    let mut off = 0usize;
    while off < max_len {
        let chunk = (max_len - off).min(32);
        let Some(bytes) = read(ptr + off, chunk) else {
            if off == 0 {
                return None;
            }
            break;
        };
        if let Some(nul) = bytes.iter().position(|&b| b == 0) {
            buf.extend_from_slice(&bytes[..nul]);
            break;
        }
        buf.extend_from_slice(&bytes);
        off += chunk;
    }
    if buf.is_empty() {
        return None;
    }
    let s = String::from_utf8_lossy(&buf).trim().to_owned();
    if s.is_empty() || s.eq_ignore_ascii_case("NULL") {
        None
    } else {
        Some(s)
    }
}

/// Whether the game's code at `at` is `expected` as the loader left it.
fn same_code(at: usize, expected: &[u8]) -> Result<(), Option<usize>> {
    let live = read(at, expected.len()).ok_or(None)?;
    if victory_loader::same_code(&live, expected) {
        return Ok(());
    }
    Err(live.iter().zip(expected).position(|(a, b)| a != b))
}

/// Whether each cheat can be made in the image at `base`.
fn verify(base: usize) -> Vec<(Cheat, Result<(), String>)> {
    verify_with(base, spawn_test_on())
}

/// The checks whose code differed at the start (set once by [`verify_with`]).
static DIFFERED: OnceLock<Vec<&'static str>> = OnceLock::new();

/// [`verify`], with the experimental ped spawn switched on or off as given.
fn verify_with(base: usize, spawn_test: bool) -> Vec<(Cheat, Result<(), String>)> {
    let mut differ: Vec<&str> = Vec::new();
    for c in &CHECKS {
        let skip = if c.at == RUN_IN_PHASE && victory_loader::queue_hook::hooked() == Some(Ok(())) {
            victory_loader::queue_hook::PROLOGUE.len()
        } else if c.at == SPAWN_PED && victory_loader::spawn_hook::hooked() == Some(Ok(())) {
            // Our own jump to the call-in (the ped spawn's hook), the rest compared.
            victory_loader::spawn_hook::JUMP_LEN
        } else {
            0
        };
        if let Err(at) = same_code(base + c.at + skip, &bytes(c.hex)[skip..]).map_err(|at| at.map(|o| o + skip)) {
            let first = at.map_or("not readable".to_owned(), |o| format!("first difference at +{o:#x}"));
            tracing::info!(what = c.what, at = format_args!("{:#x}", c.at), first = %first, "title cheats: the game's code differs from the expected");
            differ.push(c.what);
        }
    }
    let _ = DIFFERED.set(differ.clone());
    Cheat::ALL
        .iter()
        .map(|&cheat| {
            let bad: Vec<&str> = ALWAYS.iter().chain(needs(cheat)).copied().filter(|n| differ.contains(n)).collect();
            let allowed = if bad.is_empty() && matches!(cheat, Cheat::SpawnTestPed | Cheat::PullPed) && !spawn_test {
                Err("Off: the multiplayer mod's experimental ped spawn needs VICTORY_MP_SPAWNTEST=1 (back up your save first).".to_owned())
            } else if bad.is_empty() {
                Ok(())
            } else {
                Err(format!("Not offered: the game's code is not the one expected ({}; another build of the game?).", bad.join(", ")))
            };
            (cheat, allowed)
        })
        .collect()
}

/// Whether the game's code that loads the player's ped global is the one
/// expected (the `player ped` check of [`CHECKS`]): what the multiplayer mod
/// asks before it reads the ped from `[+0xab56e38]`.
pub(crate) fn player_ped_code_ok(base: usize) -> bool {
    CHECKS.iter().find(|c| c.what == "player ped").is_some_and(|c| same_code(base + c.at, &bytes(c.hex)).is_ok())
}

/// Whether the experimental ped spawn is switched on (`VICTORY_MP_SPAWNTEST=1`).
fn spawn_test_on() -> bool {
    std::env::var("VICTORY_MP_SPAWNTEST").is_ok_and(|v| v.trim() == "1")
}

/// Standard RAGE case-insensitive Jenkins One-At-A-Time 32-bit hash.
fn joaat(s: &str) -> u32 {
    let mut h = 0u32;
    for b in s.bytes() {
        let c = b.to_ascii_lowercase();
        h = h.wrapping_add(u32::from(c));
        h = h.wrapping_add(h << 10);
        h ^= h >> 6;
    }
    h = h.wrapping_add(h << 3);
    h ^= h >> 11;
    h.wrapping_add(h << 15)
}

/// Known RAGE / GTA weather type names matched against `g_pWeatherTypeTable` hashes.
const KNOWN_WEATHER_NAMES: &[&str] = &[
    "EXTRASUNNY",
    "CLEAR",
    "CLOUDS",
    "SMOG",
    "FOGGY",
    "OVERCAST",
    "RAIN",
    "THUNDER",
    "CLEARING",
    "NEUTRAL",
    "SNOW",
    "BLIZZARD",
    "SNOWLIGHT",
    "XMAS",
    "HALLOWEEN",
    "SUNNY",
    "HIGHPRESSURE",
    "MISTY",
    "DRIZZLE",
    "SHOWER",
    "HURRICANE",
    "TROPICALSTORM",
    "TROPICAL_STORM",
    "SQUALL",
    "GALE",
    "WINDY",
    "SANDSTORM",
    "SLEET",
    "HAIL",
    "STORMY",
    "STORM",
    "HUMID",
    "HAZY",
    "HAZE",
    "FOG",
    "MIST",
    "RAIN_LIGHT",
    "RAIN_HEAVY",
    "LIGHT_RAIN",
    "HEAVY_RAIN",
    "THUNDERSTORM",
    "PARTLY_CLOUDY",
    "MOSTLY_CLOUDY",
    "MOSTLY_CLEAR",
    "OVERCASTDARK",
    "CLOUDS_HIGH",
    "CLEAR_NIGHT",
    "SUNNY_WINDY",
    "RAIN_STORM",
    "THUNDER_STORM",
    "DOWNPOUR",
    "MONSOON",
    "HEATWAVE",
    "SCORCHING",
    "BREEZY",
    "BREEZE",
    "CALM",
    "FAIR",
    "FINE",
    "DRY",
    "WET",
    "LIGHTNING",
    "CYCLONE",
    "TYPHOON",
    "SUPERCELL",
    "SPRINKLE",
    "SHOWERS",
    "SCATTERED_SHOWERS",
    "ISOLATED_THUNDERSTORMS",
    "SWAMP_FOG",
    "COASTAL_FOG",
    "MORNING_FOG",
    "DENSE_FOG",
    "MORNING_MIST",
    "INTERIOR",
    "UNDERWATER",
    "SPACE",
    "TEST",
    "DEFAULT",
];

/// Known clothing category names matched against `item + 0x18` hashes.
const KNOWN_CLOTHING_CATEGORIES: &[(&str, &str)] = &[
    ("HEAD", "Head"),
    ("HAIR", "Hair"),
    ("BEARD", "Facial Hair"),
    ("FACIAL_HAIR", "Facial Hair"),
    ("HAT", "Hats"),
    ("HATS", "Hats"),
    ("HEADWEAR", "Headwear"),
    ("GLASSES", "Eyewear"),
    ("EYEWEAR", "Eyewear"),
    ("MASK", "Masks"),
    ("MASKS", "Masks"),
    ("NECK", "Neckwear"),
    ("NECKWEAR", "Neckwear"),
    ("NECKLACE", "Necklaces"),
    ("SCARF", "Scarves"),
    ("EARRINGS", "Earrings"),
    ("TORSO", "Tops"),
    ("TOP", "Tops"),
    ("TOPS", "Tops"),
    ("UPPER", "Tops"),
    ("SHIRT", "Shirts"),
    ("SHIRTS", "Shirts"),
    ("TSHIRT", "T-Shirts"),
    ("JACKET", "Jackets"),
    ("JACKETS", "Jackets"),
    ("COAT", "Coats"),
    ("COATS", "Coats"),
    ("OUTERWEAR", "Outerwear"),
    ("VEST", "Vests"),
    ("VESTS", "Vests"),
    ("HOODIE", "Hoodies"),
    ("SWEATER", "Sweaters"),
    ("DRESS", "Dresses"),
    ("DRESSES", "Dresses"),
    ("SUIT", "Suits"),
    ("SUITS", "Suits"),
    ("FULLBODY", "Full Body"),
    ("OUTFIT", "Outfits"),
    ("PANTS", "Pants"),
    ("BOTTOM", "Bottoms"),
    ("BOTTOMS", "Bottoms"),
    ("LOWER", "Bottoms"),
    ("SHORTS", "Shorts"),
    ("SKIRT", "Skirts"),
    ("SKIRTS", "Skirts"),
    ("JEANS", "Jeans"),
    ("FEET", "Footwear"),
    ("FOOTWEAR", "Footwear"),
    ("SHOE", "Shoes"),
    ("SHOES", "Shoes"),
    ("BOOTS", "Boots"),
    ("SOCKS", "Socks"),
    ("GLOVES", "Gloves"),
    ("HANDS", "Hands"),
    ("WATCH", "Watches"),
    ("WATCHES", "Watches"),
    ("WRIST", "Wristwear"),
    ("BRACELET", "Bracelets"),
    ("RING", "Rings"),
    ("RINGS", "Rings"),
    ("BAG", "Bags"),
    ("BAGS", "Bags"),
    ("BACKPACK", "Backpacks"),
    ("BELT", "Belts"),
    ("BELTS", "Belts"),
    ("ACCESSORY", "Accessories"),
    ("ACCESSORIES", "Accessories"),
    ("ACCS", "Accessories"),
    ("UNDERWEAR", "Underwear"),
    ("SWIMWEAR", "Swimwear"),
    ("MAKEUP", "Makeup"),
    ("COSMETICS", "Cosmetics"),
    ("TATTOO", "Tattoos"),
    ("TATTOOS", "Tattoos"),
    ("ARMOR", "Armor"),
    ("PARACHUTE", "Parachute"),
    ("PLCLTHHEAD", "Head"),
    ("PLCLTHFEET", "Footwear"),
    ("PLCLTHACCS", "Accessories"),
    ("PLCLTHTOPS", "Tops"),
    ("PLCLTHBOTTOMS", "Bottoms"),
    ("PLCLTHCOSMETICS", "Cosmetics"),
    ("PLCLTHHAIR", "Hair"),
    ("PLCLTHOUTFIT", "Outfits"),
    ("CLOTHING_TOP", "Tops"),
    ("CLOTHING_BOTTOM", "Bottoms"),
    ("CLOTHING_SHOES", "Shoes"),
    ("CLOTHING_HAT", "Hats"),
    ("CLOTHING_GLASSES", "Eyewear"),
    ("CLOTHING_ACCESSORY", "Accessories"),
    ("CLOTHING_JACKET", "Jackets"),
    ("CLOTHING_SHIRT", "Shirts"),
    ("CLOTHING_PANTS", "Pants"),
    ("CLOTHING_BAG", "Bags"),
    ("CLOTHING_GLOVES", "Gloves"),
    ("CLOTHING_MASK", "Masks"),
    ("CLOTHING_WATCH", "Watches"),
    ("CLOTHING_JEWELRY", "Jewelry"),
    ("JEWELRY", "Jewelry"),
];

fn title_case_identifier(raw: &str) -> String {
    raw.split('_')
        .filter(|p| !p.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str().to_ascii_lowercase()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn weather_name_from_hash(base: usize, hash: u32, index: u32) -> String {
    for &name in KNOWN_WEATHER_NAMES {
        if joaat(name) == hash {
            return title_case_identifier(name);
        }
    }
    if let Some(loc) = localized_string(base, hash) {
        return loc;
    }
    format!("Weather #{} ({hash:#010x})", index + 1)
}

/// Strips RAGE inline formatting tags like `~s~`, `~w~`, `~h~`, `~n~` and collapses whitespace.
fn clean_gxt_text(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '~' {
            // Skip until the matching `~` (max 16 chars so literal `~` isn't eaten).
            let mut look = chars.clone();
            let mut tag_len = 0usize;
            let mut closed = false;
            while let Some(tc) = look.next() {
                if tc == '~' {
                    closed = true;
                    break;
                }
                tag_len += 1;
                if tag_len > 16 {
                    break;
                }
            }
            if closed && tag_len > 0 {
                // `~n~` is a newline -> turn into space.
                let is_nl = tag_len == 1 && matches!(chars.peek(), Some('n' | 'N'));
                for _ in 0..=tag_len {
                    let _ = chars.next();
                }
                if is_nl {
                    out.push(' ');
                }
                continue;
            }
        }
        if c == '\r' || c == '\n' || c == '\t' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    let collapsed: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() || collapsed.eq_ignore_ascii_case("NULL") {
        None
    } else {
        Some(collapsed)
    }
}

fn known_clothing_category_label(cat_hash: u32) -> Option<&'static str> {
    if cat_hash == 0 {
        return None;
    }
    KNOWN_CLOTHING_CATEGORIES
        .iter()
        .find_map(|&(key, label)| (joaat(key) == cat_hash).then_some(label))
}

/// Calls `TEXT_GetLocalizedStringByHash(hash, 0)` safely.
fn localized_string(base: usize, hash: u32) -> Option<String> {
    if hash == 0 {
        return None;
    }
    type GetText = unsafe extern "system" fn(u32, u32) -> usize;
    // SAFETY: verified at load; returns a C string pointer or null when second arg is 0.
    let ptr = unsafe { game::<GetText>(base, TEXT_GET_LOCALIZED)(hash, 0) };
    let raw = read_cstr(ptr, 160)?;
    clean_gxt_text(&raw)
}

/// The image the cheats act on (set at start; a test's fake one).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// What [`verify`] found, once the image is there.
static ALLOWED: OnceLock<Vec<(Cheat, Result<(), String>)>> = OnceLock::new();

/// Rich cheat dispatch table keyed by u32 ticket (so `COPY_U32` closures work
/// for arbitrary 64-bit vehicle hashes, clothing hashes, etc.).
static NEXT_TICKET: AtomicU32 = AtomicU32::new(1);
static DISPATCH_SLOTS: Mutex<VecDeque<(u32, Cheat)>> = Mutex::new(VecDeque::new());

fn stash_cheat(cheat: Cheat) -> u32 {
    let mut ticket = NEXT_TICKET.fetch_add(1, Relaxed);
    if ticket == 0 || ticket == TICK_SENTINEL {
        ticket = NEXT_TICKET.fetch_add(2, Relaxed);
    }
    let mut slots = DISPATCH_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    if slots.len() >= 64 {
        slots.pop_front();
    }
    slots.push_back((ticket, cheat));
    ticket
}

fn take_stashed(ticket: u32) -> Option<Cheat> {
    let mut slots = DISPATCH_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    let pos = slots.iter().position(|(id, _)| *id == ticket)?;
    slots.remove(pos).map(|(_, c)| c)
}

/// Persistent toggle & spawner state.
static GOD: AtomicBool = AtomicBool::new(false);
static NEVER_WANTED: AtomicBool = AtomicBool::new(false);
static VEH_GOD: AtomicBool = AtomicBool::new(false);
static TICK_LAST: AtomicU64 = AtomicU64::new(0);
static GOD_REFILLS: AtomicU64 = AtomicU64::new(0);
static GOD_LOGGED: AtomicU64 = AtomicU64::new(0);
/// Entity ID of the last vehicle we spawned (for Warp / Delete).
static LAST_SPAWNED_VEH_ID: AtomicU32 = AtomicU32::new(0);
/// Catalog refresh state: tracks last discovered ped model hash & count.
static CATALOGS_LOADED: AtomicBool = AtomicBool::new(false);
static LAST_CATALOG_CHECK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_PED_MODEL_HASH: AtomicU64 = AtomicU64::new(0);

fn any_ticking() -> bool {
    GOD.load(Relaxed) || NEVER_WANTED.load(Relaxed) || VEH_GOD.load(Relaxed) || !CATALOGS_LOADED.load(Relaxed)
}

fn sync_ticking() {
    feed::set_cheat_ticking(any_ticking() || mp_ticking());
}

/// Whether the multiplayer mod's turns (a pulled pedestrian, stand-ins, the world and car syncs) want the game's update.
fn mp_ticking() -> bool {
    PULL_PED.load(Relaxed) != 0 || PUPPET_COUNT.load(Relaxed) != 0 || WORLD_ON.load(Relaxed) || CARS_ON.load(Relaxed)
}

/// Starts the check of the image at `base`.
pub(crate) fn start(base: usize) {
    if base == 0 {
        return;
    }
    BASE.store(base, Relaxed);
    feed::set_cheat_thread_point(thread_point);
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("victory-title-cheats".into()).spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            let allowed = verify(base);
            let bad: Vec<String> = allowed.iter().filter_map(|(c, a)| a.as_ref().err().map(|why| format!("{}: {why}", c.label()))).collect();
            if bad.is_empty() {
                tracing::info!("title cheats: all game functions verified (revamped Cheats tab ready)");
            } else {
                tracing::info!(not_offered = %bad.join(" | "), "title cheats: some are not offered");
            }
            feed::publish_cheats(allowed.clone());
            let _ = ALLOWED.set(allowed);
            // Enable ticking briefly so catalogs auto-populate once in world.
            sync_ticking();
        });
    });
}

fn thread_has_queues() -> bool {
    let tls: usize;
    // SAFETY: reads the TEB's TLS array pointer (gs:[0x58] on x64 Windows).
    unsafe { std::arch::asm!("mov {}, qword ptr gs:[0x58]", out(reg) tls, options(nostack, readonly, preserves_flags)) };
    let base = BASE.load(Relaxed);
    let fallback = peek(base + PHASE_FALLBACK + PHASE as usize * 4, 4).map(|v| v as u32 as i32);
    block_has_queues(tls, victory_loader::image_tls_index(), fallback)
}

fn block_has_queues(tls: usize, index: u32, fallback: Option<i32>) -> bool {
    let ready = || -> Option<bool> {
        let block = peek(tls + index as usize * 8, 8)? as usize;
        let initialised = peek(block + 8, 1)? != 0;
        let queues = peek(block + 0x1400, 8)? as usize;
        let mut queue = peek(queues + PHASE as usize * 8, 8)?;
        if queue == 0
            && let Some(other) = fallback.filter(|&f| (0..32).contains(&f))
        {
            queue = peek(queues + other as usize * 8, 8)?;
        }
        Some(initialised && queues != 0 && queue != 0)
    };
    tls != 0 && ready().unwrap_or(false)
}

fn thread_point() {
    point(false);
}

pub(crate) fn update_point() {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("VICTORY_CHEATS_ON_UPDATE").is_none_or(|v| v != "0"))
        && (feed::cheats_pending() || any_ticking() || mp_ticking() || !feed::cheats_enabled())
    {
        point(true);
    }
}

pub(crate) fn queue_point(_phase: i32, _closure: usize) {
    if !feed::cheat_wants_thread() {
        return;
    }
    thread_local! {
        static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if INSIDE.with(|i| i.replace(true)) {
        return;
    }
    let _ = std::panic::catch_unwind(|| point(false));
    INSIDE.with(|i| i.set(false));
}

fn say_queues(on_update: bool, has: bool) {
    static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
    let thread = crate::title_settings::thread_id();
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if seen.len() >= 8 || seen.contains(&thread) {
        return;
    }
    seen.push(thread);
    tracing::info!(thread, on_update, has_queues = has, "title cheats: a thread of the game's called in with a cheat waiting");
}

fn millis_since_start() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64 + 1
}

fn tick_due() -> bool {
    millis_since_start().saturating_sub(TICK_LAST.load(Relaxed)) >= TICK_EVERY.as_millis() as u64
}

fn is_allowed(allowed: &[(Cheat, Result<(), String>)], cheat: Cheat) -> Result<(), String> {
    allowed
        .iter()
        .find(|a| a.0 == cheat.kind())
        .map(|a| a.1.clone())
        .unwrap_or_else(|| Err("Unknown cheat.".to_owned()))
}

fn point(on_update: bool) {
    if !feed::cheats_enabled() {
        feed::drop_cheat_requests("Not made: the Cheats tab was turned off.");
        let mut turned_off = false;
        if PULL_PED.swap(0, Relaxed) != 0 {
            turned_off = true;
            tracing::info!("title cheats: the pulled pedestrian is let go (the Cheats tab was turned off)");
        }
        if GOD.swap(false, Relaxed) {
            feed::set_god_mode(false);
            feed::cheat_outcome(Cheat::GodMode(false), Outcome::Applied, "Off: the Cheats tab was turned off.".to_owned());
            turned_off = true;
        }
        if NEVER_WANTED.swap(false, Relaxed) {
            feed::set_never_wanted(false);
            turned_off = true;
        }
        if VEH_GOD.swap(false, Relaxed) {
            feed::set_vehicle_god_mode(false);
            turned_off = true;
        }
        if turned_off {
            sync_ticking();
        }
        return;
    }
    let base = BASE.load(Relaxed);
    let Some(allowed) = ALLOWED.get() else { return };
    if base == 0 {
        return;
    }
    let want_tick = any_ticking() && tick_due();
    let pull_due = (PULL_PED.load(Relaxed) != 0 || PUPPET_COUNT.load(Relaxed) != 0)
        && millis_since_start().saturating_sub(PULL_LAST.load(Relaxed)) >= PULL_EVERY_MS;
    let world_due = WORLD_ON.load(Relaxed) && millis_since_start().saturating_sub(WORLD_LAST.load(Relaxed)) >= WORLD_EVERY_MS;
    let since_car = millis_since_start().saturating_sub(CAR_LAST.load(Relaxed));
    // (One waiting at a time; one handed over that never ran is given up after half a second.)
    let car_due = CARS_ON.load(Relaxed) && since_car >= CAR_EVERY_MS && (!CAR_QUEUED.load(Relaxed) || since_car > 500);
    if !feed::cheats_pending() && !want_tick && !pull_due && !world_due && !car_due {
        return;
    }
    let has_queues = thread_has_queues();
    if feed::cheats_pending() {
        say_queues(on_update, has_queues);
    }
    if !has_queues && !on_update {
        static SAID: AtomicBool = AtomicBool::new(false);
        if feed::cheat_request_age().is_some_and(|age| age > Duration::from_secs(5)) && !SAID.swap(true, Relaxed) {
            tracing::info!("title cheats: a cheat waits; the game's calls into ours so far came from threads without its task queues");
        }
        return;
    }
    let hand = |ticket: u32| {
        if has_queues {
            hand_to_game(base, ticket);
        } else {
            run(&ticket);
        }
    };
    while let Some(cheat) = feed::take_cheat_request() {
        match is_allowed(allowed, cheat) {
            Ok(()) if has_queues => queue(base, cheat),
            Ok(()) => {
                tracing::info!(
                    cheat = cheat.label(),
                    thread = crate::title_settings::thread_id(),
                    "title cheats: made at once on the game's update thread (it has no task queues)"
                );
                let ticket = stash_cheat(cheat);
                run(&ticket);
            }
            Err(why) => feed::cheat_outcome(cheat, Outcome::Refused, why),
        }
    }
    if want_tick {
        TICK_LAST.store(millis_since_start(), Relaxed);
        hand(TICK_SENTINEL);
    }
    if pull_due && (PULL_PED.load(Relaxed) != 0 || PUPPET_COUNT.load(Relaxed) != 0) {
        PULL_LAST.store(millis_since_start(), Relaxed);
        hand(PULL_TICK);
    }
    if world_due {
        WORLD_LAST.store(millis_since_start(), Relaxed);
        hand(WORLD_TICK);
    }
    if car_due {
        CAR_LAST.store(millis_since_start(), Relaxed);
        CAR_QUEUED.store(true, Relaxed);
        hand(CAR_TICK);
    }
}

// ---- The multiplayer car sync: a remote driver's car, of the same model, kept where they are ----

static CARS_ON: AtomicBool = AtomicBool::new(false);
static CAR_LAST: AtomicU64 = AtomicU64::new(0);
/// A car tick is handed to the game and has not run yet (one at a time).
static CAR_QUEUED: AtomicBool = AtomicBool::new(false);

/// A remote player driving: their car's model and where it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CarTarget {
    pub player: u8,
    pub hash: u64,
    pub pos: [f32; 3],
    /// Metres a second, and when `pos` was: where it is placed is carried on from there.
    pub vel: [f32; 3],
    pub at: std::time::Instant,
    pub heading: f32,
    pub pitch: f32,
    pub roll: f32,
}

#[derive(Clone, Debug)]
struct RemoteCar {
    target: CarTarget,
    /// The game's vehicle that stands for it (0: none yet), its id and class word.
    vehicle: usize,
    id: u32,
    class: u64,
    /// When the spawner was last asked for it, and how often.
    asked_ms: u64,
    asks: u32,
    /// Our model request (a handle the game writes; boxed so its address stays), 0: none,
    /// and since when it waits.
    request: usize,
    request_ms: u64,
    /// The spawner was asked (the game makes the vehicle some frames later, through a
    /// callback): since when, the model's info a new vehicle of it has at +0x20, and the
    /// vehicles that were there before.
    pending_ms: u64,
    info: usize,
    /// (slot, id): a slot the game reuses (it keeps one cheat vehicle) gets a new id.
    before: Vec<(usize, u32)>,
    /// A car that was already there (ours, left where they sit in it): taken, never removed.
    adopted: bool,
}

/// The held request's handle for the game (zeroed, at a fixed address).
fn new_request() -> usize {
    Box::into_raw(Box::new([0u64; 2])) as usize
}

fn drop_request(base: usize, request: usize) {
    if request == 0 {
        return;
    }
    type Release = unsafe extern "system" fn(usize);
    // SAFETY: the game's request release (compared at load) on a request of ours.
    unsafe { game::<Release>(base, MODEL_REQUEST_RELEASE)(request) };
    // SAFETY: made by `new_request`, released above, used no more.
    drop(unsafe { Box::from_raw(request as *mut [u64; 2]) });
}

fn model_checks_ok() -> bool {
    DIFFERED.get().is_some_and(|d| !["model request", "model request ready", "model request release"].iter().any(|w| d.contains(w)))
}

static CAR_TARGETS: std::sync::Mutex<Vec<CarTarget>> = std::sync::Mutex::new(Vec::new());
static CARS: std::sync::Mutex<Vec<RemoteCar>> = std::sync::Mutex::new(Vec::new());

/// A driver is wanted from the next swapped spawn (a remote player drives).
static SWAP_WANT_DRIVER: AtomicBool = AtomicBool::new(false);
/// The ped the last driver swap made (0: none).
static SWAPPED_AS_DRIVER: AtomicUsize = AtomicUsize::new(0);
/// Each remote driver's car of the game's traffic, with their stand-in in it: (player, vehicle,
/// its id, its class word).
static PUPPET_CARS: std::sync::Mutex<Vec<(u8, usize, u32, u64)>> = std::sync::Mutex::new(Vec::new());

fn set_puppet_car(player: u8, vehicle: usize, id: u32, class: u64) {
    let mut cars = PUPPET_CARS.lock().unwrap_or_else(|e| e.into_inner());
    cars.retain(|c| c.0 != player);
    cars.push((player, vehicle, id, class));
}

/// The stand-in's car of a remote driver, while it is still that vehicle.
fn puppet_car_full(player: u8) -> Option<(usize, u32, u64)> {
    let mut cars = PUPPET_CARS.lock().unwrap_or_else(|e| e.into_inner());
    cars.retain(|c| peek(c.1, 8) == Some(c.3) && peek(c.1 + ENTITY_ID, 4) == Some(u64::from(c.2)));
    cars.iter().find(|c| c.0 == player).map(|c| (c.1, c.2, c.3))
}

fn puppet_car(player: u8) -> usize {
    puppet_car_full(player).map_or(0, |c| c.0)
}

/// Has the game remove `entity` (a live ped or vehicle of its own), as its own commands do.
fn delete_entity(base: usize, entity: usize) {
    if entity == 0 || DIFFERED.get().is_none_or(|d| d.contains(&"delete entity")) {
        return;
    }
    type Delete = unsafe extern "system" fn(usize, u32) -> u8;
    // SAFETY: the game's removal (compared at load), with the arguments the cheat spawner passes
    // (the entity, 0), on the game's update, with a live entity (checked by the callers).
    unsafe { game::<Delete>(base, DELETE_ENTITY)(entity, 0) };
}

/// The stand-ins of players who left (ped, its id): removed on the game's next update.
static LEFT_PEDS: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());

/// Remote players whose car is to be made anew: when it was asked, and whether it was done.
static REMAKE: std::sync::Mutex<Vec<(u8, u64, bool)>> = std::sync::Mutex::new(Vec::new());
/// At most once in this long for a player's car (ms).
const REMAKE_EVERY_MS: u64 = 20_000;

/// Asks for a remote player's car to be made anew (`car_tick`).
fn remake_car(player: u8) {
    let now = millis_since_start();
    let mut list = REMAKE.lock().unwrap_or_else(|e| e.into_inner());
    if list.iter().any(|(p, at, _)| *p == player && now.saturating_sub(*at) < REMAKE_EVERY_MS) {
        return;
    }
    list.retain(|(p, _, _)| *p != player);
    list.push((player, now, false));
    tracing::info!(player, "multiplayer: a stand-in the game removed while seated blocks its seat; the car is made anew");
}

/// Whether a remote car's vehicle is still the one made (not removed, its slot not reused).
fn car_alive(c: &RemoteCar) -> bool {
    peek(c.vehicle, 8) == Some(c.class) && peek(c.vehicle + ENTITY_ID, 4) == Some(u64::from(c.id))
}

/// The vehicle made for a remote player's car, if there is one now.
fn car_of(player: u8) -> usize {
    CARS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|c| c.target.player == player).map_or(0, |c| c.vehicle)
}

/// Whether `ped` sits in `vehicle` now (its seat record).
fn sits_in(base: usize, ped: usize, vehicle: usize) -> bool {
    let c = seat_component(base, ped);
    // (The flags are not asked: a seated driver's went from 0x20 to 0, 0x200 and 0x300200 while it
    // sat on, 2026-12-04; one not seated has no vehicle here.)
    c != 0 && (peek(c + SEAT_VEHICLE, 8) == Some(vehicle as u64) || peek(c + SEAT_DRIVEN, 8) == Some(vehicle as u64))
}

/// What putting a ped in a seat came to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seated {
    Sat,
    /// The vehicle has no such seat, or someone is in it.
    NoSeat,
    /// Refused for another reason (asked again later).
    Refused,
}

/// Puts `ped` straight into `seat` of `vehicle` with the game's own warp.
fn seat_ped(base: usize, ped: usize, vehicle: usize, seat: u32) -> Seated {
    if !DIFFERED.get().is_some_and(|d| !["seat a ped", "seat component", "set in seat"].iter().any(|w| d.contains(w))) {
        return Seated::Refused;
    }
    // Its first checks, asked before (what said no, if it does not sit).
    let (allowed, why) = seat_refusal(base, ped, vehicle, seat, seat_component(base, ped));
    type Seat = unsafe extern "system" fn(usize, usize, u32, u64, f32);
    // SAFETY: the game's own seating (compared at load), with the arguments its command
    // callers pass (+0x42fd0f0, +0x4c6c010: ped, vehicle, seat, flags, -1.0), on the game's
    // update, with a live ped and vehicle of the game's (checked by the callers).
    unsafe { game::<Seat>(base, SEAT_PED)(ped, vehicle, seat, SEAT_WARP_FLAGS, -1.0) };
    let sat = sits_in(base, ped, vehicle);
    // Not sat: the seat is passed over for a while (missing, or still held by a stand-in the
    // game removed while it sat there, which the game goes on counting as in it).
    if !sat {
        let mut bad = BAD_SEATS.lock().unwrap_or_else(|e| e.into_inner());
        bad.push((vehicle, seat, millis_since_start()));
        if bad.len() > 64 {
            bad.remove(0);
        }
    }
    let result = if sat {
        Seated::Sat
    } else if !allowed {
        Seated::NoSeat
    } else {
        Seated::Refused
    };
    let why = if sat { "" } else { why.as_str() };
    tracing::info!(
        ped = format_args!("{ped:#x}"),
        vehicle = format_args!("{vehicle:#x}"),
        seat,
        after = ?player_world(ped).map(|(p, _)| p),
        car = ?player_world(vehicle).map(|(p, _)| p),
        ?result,
        why,
        "multiplayer: a remote player's character was put in a seat"
    );
    result
}

/// The first checks of the seat function (+0x1628870), asked again: the seat allowed (by the
/// ped's kind), the vehicle's flag 4 at +0x6a0 of its component, the seat component's +0x910
/// (-1: nothing pending), and the vehicle known to +0x56de360.
fn seat_refusal(base: usize, ped: usize, vehicle: usize, seat: u32, c: usize) -> (bool, String) {
    let (Some(ped_id), Some(veh_id)) = (peek(ped + ENTITY_ID, 4), peek(vehicle + ENTITY_ID, 4)) else { return (true, "no ids".into()) };
    type ById = unsafe extern "system" fn(u32) -> usize;
    type SeatOk = unsafe extern "system" fn(usize, u32) -> u8;
    type PedSeatOk = unsafe extern "system" fn(usize, usize, u32) -> u8;
    type Known = unsafe extern "system" fn(usize, usize) -> usize;
    // SAFETY: the lookups and checks the seat function makes itself before seating, with the
    // same arguments, on the game's update (read-only queries).
    unsafe {
        let kind = game::<ById>(base, 0x51d_b530)(ped_id as u32);
        let allowed = if kind != 0 { game::<SeatOk>(base, 0x50e_1860)(vehicle, seat) } else { game::<PedSeatOk>(base, 0x14e_2040)(ped, vehicle, seat) };
        let vc = game::<ById>(base, 0x4db_6340)(veh_id as u32);
        let flag = if vc == 0 { None } else { peek(vc + 0x6a0, 1) };
        let pending = if c == 0 { None } else { peek(c + 0x910, 4) };
        let table = peek(base + 0xab5_6e30, 8).unwrap_or(0) as usize;
        let known = if table == 0 { 0 } else { game::<Known>(base, 0x56d_e360)(table, vehicle) };
        // The seat check's (+0x14e2040) own steps, when it says no.
        let mut steps = String::new();
        if allowed == 0 && kind == 0 {
            type Lay = unsafe extern "system" fn(usize, u32) -> usize;
            type Bit = unsafe extern "system" fn(u32, u32) -> u8;
            type Veh = unsafe extern "system" fn(usize) -> u8;
            type VehSeat = unsafe extern "system" fn(usize, u32) -> u8;
            let bit = |words: usize, n: u32| peek(words + 0x30 + (n as usize >> 5) * 4, 4).is_some_and(|w| w >> (n & 31) & 1 != 0);
            let lay = game::<ById>(base, 0x4eb_3780)(veh_id as u32);
            let layout = if lay == 0 { 0 } else { peek(lay + 8, 8).unwrap_or(0) as usize };
            let seat_info = if layout == 0 { 0 } else { game::<Lay>(base, 0x530_5130)(layout, seat) };
            let entry = if layout == 0 { 0 } else { game::<Lay>(base, 0x51e_ddd0)(layout, seat) };
            let special = game::<ById>(base, 0x4fa_b120)(ped_id as u32);
            let seat_words = if seat_info == 0 { 0 } else { peek(seat_info + 0x10, 8).unwrap_or(0) as usize };
            let (b2b, b17) = if seat_words == 0 { (false, false) } else { (bit(seat_words, 0x2b), bit(seat_words, 0x17)) };
            let entry_words = if entry == 0 { 0 } else { peek(entry + 0x10, 8).unwrap_or(0) as usize };
            let f2a = if entry_words == 0 { 0 } else { game::<Bit>(base, 0x66_18e0)(peek(entry_words + 0x20, 4).unwrap_or(0) as u32, 0x2a) };
            let e68 = game::<Veh>(base, 0x4e6_8010)(vehicle);
            let free = if layout == 0 { 0 } else { game::<VehSeat>(base, 0x14e_1c20)(vehicle, seat) };
            let seats: Vec<u32> = (0..8u32).filter(|k| game::<PedSeatOk>(base, 0x14e_2040)(ped, vehicle, *k) != 0).collect();
            // The vehicle's seat record (+0x4db62b0: its component's +0x668, or +0x670 when set) and
            // the seat count there (+0x83d), for it and the game's own cars of its model.
            let record = |v: usize| -> (usize, u64) {
                let Some(id) = peek(v + ENTITY_ID, 4) else { return (0, 0) };
                let comp = game::<ById>(base, 0x4db_6340)(id as u32);
                if comp == 0 {
                    return (0, 0);
                }
                let r = peek(comp + 0x670, 8).filter(|r| *r != 0).or_else(|| peek(comp + 0x668, 8)).unwrap_or(0) as usize;
                (r, if r == 0 { 0 } else { peek(r + 0x83d, 1).unwrap_or(0) })
            };
            let info = peek(vehicle + 0x20, 8);
            let same: Vec<String> = live_vehicles(base)
                .into_iter()
                .filter(|v| v.0 != vehicle && peek(v.0 + 0x20, 8) == info)
                .take(4)
                .map(|v| {
                    let (r, n) = record(v.0);
                    format!("{:#x}:{r:#x}:{n}:{:?}", v.0, peek(r + 0x838, 8).map(|w| format!("{w:#x}")))
                })
                .collect();
            let (r, n) = record(vehicle);
            // Once: the models of the vehicles about, with their seat counts (a model to test with).
            static MODELS_SAID: AtomicBool = AtomicBool::new(false);
            if n == 0 && !MODELS_SAID.swap(true, Relaxed) {
                let mut models: Vec<(u64, u64)> = Vec::new();
                for v in live_vehicles(base) {
                    let hash = peek(v.0 + 0x20, 8).and_then(|i| peek(i as usize + 0x60, 8)).unwrap_or(0);
                    if hash != 0 && !models.iter().any(|m| m.0 == hash) {
                        models.push((hash, record(v.0).1));
                    }
                }
                tracing::info!(models = ?models.iter().map(|m| format!("{:#018x}:{}", m.0, m.1)).collect::<Vec<_>>(), "multiplayer: the vehicle models about and their seats");
            }
            steps = format!(" record={r:#x} seats={n} w838={:?} same_model={same:?}", peek(r + 0x838, 8).map(|w| format!("{w:#x}")));
            steps += &format!(" lay={lay:#x} seat_info={seat_info:#x} entry={entry:#x} special={special:#x} b2b={b2b} b17={b17} f2a={f2a} e68={e68} free={free} allowed_seats={seats:?}");
        }
        (allowed != 0, format!("kind={kind:#x} allowed={allowed} veh6a0={flag:?} c={c:#x} c910={pending:?} known={known:#x}{steps}"))
    }
}

/// The remote drivers to show a car for (the multiplayer thread, every read).
pub(crate) fn set_remote_cars(targets: Vec<CarTarget>) {
    if !puppets_allowed() {
        return;
    }
    let on = !targets.is_empty();
    *CAR_TARGETS.lock().unwrap_or_else(|e| e.into_inner()) = targets;
    if on && !CARS_ON.swap(true, Relaxed) {
        feed::set_cheat_ticking(true);
    }
}

/// Where a model's info holds its 64-bit hash (found once from the cheat vehicles' models).
static VEHICLE_HASH_AT: OnceLock<Option<usize>> = OnceLock::new();

/// A vehicle's model hash: its model info (`+0x20`, as a ped's) at the offset found.
pub(crate) fn vehicle_model_hash(vehicle: usize) -> Option<u64> {
    let at = (*VEHICLE_HASH_AT.get()?)?;
    let info = peek(vehicle + 0x20, 8)? as usize;
    peek(info + at, 8).filter(|h| *h != 0)
}

/// A byte that, when set, stops the game's cheat vehicles 7 and 10 (their wrappers' guard).
const SPAWN_BLOCKED: usize = 0x98f_78a9;

/// One of the game's cheat vehicles: its cheat number and model hash (what the
/// multiplayer car sync looks a model's hash up by).
struct CheatVehicle {
    number: u8,
    hash: u64,
}

/// The game's cheat vehicles 7-15 (12 spawns 7's model and is left out).
const VEHICLES: [CheatVehicle; 8] = [
    CheatVehicle { number: 7, hash: 0x1d27_91ce_e56c_976b },
    CheatVehicle { number: 8, hash: 0x3b9b_283a_5603_d341 },
    CheatVehicle { number: 9, hash: 0x4e86_41a5_68ee_2d15 },
    CheatVehicle { number: 10, hash: 0x71c4_65a1_4056_5342 },
    CheatVehicle { number: 11, hash: 0xc39f_87f8_ecbd_a3fb },
    CheatVehicle { number: 13, hash: 0x76e8_a9ba_e0c0_7d92 },
    CheatVehicle { number: 14, hash: 0x53b4_cee6_bf57_a0ac },
    CheatVehicle { number: 15, hash: 0x10d3_23d5_55ac_74db },
];

/// Finds [`VEHICLE_HASH_AT`]: the offset in each cheat vehicle's model info that holds its
/// hash (on the game's update: the lookup is the game's).
fn find_vehicle_hash_at(base: usize) -> Option<usize> {
    if !cheat_allowed(Cheat::SpawnVehicle { hash: 0, warp_in: false }) {
        return None;
    }
    type Lookup = unsafe extern "system" fn(u64, *mut u32, u8) -> usize;
    let mut found: Vec<Option<usize>> = Vec::new();
    for v in VEHICLES {
        let mut index = NO_MODEL;
        // SAFETY: the model registry's lookup (compared at load), as the spawner calls it.
        let info = unsafe { game::<Lookup>(base, MODEL_LOOKUP)(v.hash, &mut index, 0) };
        if info == 0 {
            continue;
        }
        let bytes = read(info, 0x400).unwrap_or_default();
        let at = (0..bytes.len().saturating_sub(7)).step_by(8).find(|&o| bytes[o..o + 8] == v.hash.to_le_bytes());
        tracing::info!(cheat = v.number, hash = format_args!("{:#018x}", v.hash), info = format_args!("{info:#x}"), at = ?at.map(|a| format!("{a:#x}")), "multiplayer: where a vehicle model's info holds its hash");
        found.push(at);
    }
    let first = found.iter().flatten().next().copied();
    (first.is_some() && found.iter().flatten().all(|a| Some(*a) == first)).then_some(first).flatten()
}

/// The live vehicles of the spawner's pool (`[+0xabbe8c8]`, laid out as the ped pool): those
/// whose class word, model info and id are set.
fn live_vehicles(base: usize) -> Vec<(usize, u32, u64)> {
    let Some(pool) = peek(base + SPAWN_POOL, 8).map(|p| p as usize) else { return Vec::new() };
    let (Some(storage), Some(elem), Some(capacity)) = (peek(pool, 8), peek(pool + 8, 4), peek(pool + 0xc, 4)) else { return Vec::new() };
    let (storage, elem, capacity) = (storage as usize, elem as usize, capacity as usize);
    if storage == 0 || elem == 0 || elem > 0x10000 || capacity == 0 || capacity > 100_000 {
        return Vec::new();
    }
    (0..capacity)
        .filter_map(|i| {
            let v = storage + i * elem;
            let class = peek(v, 8).filter(|c| *c > 0x10000)?;
            peek(v + 0x20, 8).filter(|m| *m != 0)?;
            let id = peek(v + ENTITY_ID, 4).filter(|id| *id != 0)? as u32;
            Some((v, id, class))
        })
        .collect()
}

/// The rows of a body facing `heading` with its nose `pitch` up and rolled `roll` right.
fn rows_for(heading: f32, pitch: f32, roll: f32) -> [[f32; 3]; 3] {
    let (sh, ch) = heading.sin_cos();
    let (sp, cp) = pitch.sin_cos();
    let fwd = [cp * ch, cp * sh, sp];
    let right0 = [sh, -ch, 0.0];
    let up0 = [right0[1] * fwd[2] - right0[2] * fwd[1], right0[2] * fwd[0] - right0[0] * fwd[2], right0[0] * fwd[1] - right0[1] * fwd[0]];
    let (sr, cr) = roll.sin_cos();
    let right = [0, 1, 2].map(|i| right0[i] * cr - up0[i] * sr);
    let up = [0, 1, 2].map(|i| up0[i] * cr + right0[i] * sr);
    [right, fwd, up]
}

/// On the game's update: each remote driver's car made (the game's own cheat spawner, with
/// their model) and put where they are, turned as their car is.
fn car_tick(base: usize) {
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    if player == 0 || !cheat_allowed(Cheat::SpawnVehicle { hash: 0, warp_in: false }) || !cheat_allowed(Cheat::PullPed) {
        return;
    }
    let targets = CAR_TARGETS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut cars = CARS.lock().unwrap_or_else(|e| e.into_inner());
    let in_ours = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
    cars.retain(|c| {
        let keep = targets.iter().any(|t| t.player == c.target.player && t.hash == c.target.hash);
        if !keep {
            drop_request(base, c.request);
            // Its driver left (or changed car): the car goes too, unless we sit in it.
            if c.vehicle != 0 && c.vehicle != in_ours && !c.adopted && car_alive(c) {
                delete_entity(base, c.vehicle);
                tracing::info!(player = c.target.player, vehicle = format_args!("{:#x}", c.vehicle), "multiplayer: a remote driver's car is removed (they left or changed car)");
            }
        }
        keep
    });
    for t in &targets {
        match cars.iter_mut().find(|c| c.target.player == t.player) {
            Some(c) => c.target = *t,
            None => cars.push(RemoteCar {
                target: *t,
                vehicle: 0,
                id: 0,
                class: 0,
                asked_ms: 0,
                asks: 0,
                request: 0,
                request_ms: 0,
                pending_ms: 0,
                info: 0,
                before: Vec::new(),
                adopted: false,
            }),
        }
    }
    if cars.is_empty() {
        if targets.is_empty() {
            CARS_ON.store(false, Relaxed);
            set_ticking(PUPPET_COUNT.load(Relaxed) != 0 || GOD.load(Relaxed) || PULL_PED.load(Relaxed) != 0);
        }
        return;
    }
    let now = millis_since_start();
    // (Each made vehicle is one remote player's: one taken in this pass is not taken again.)
    let mut theirs: Vec<usize> = cars.iter().map(|c| c.vehicle).filter(|v| *v != 0).collect();
    for c in cars.iter_mut() {
        // The remote driver's stand-in sits in a car of the game's: that one is theirs.
        if let Some((v, id, class)) = puppet_car_full(c.target.player)
            && c.vehicle != v
        {
            (c.vehicle, c.id, c.class) = (v, id, class);
            c.pending_ms = 0;
            drop_request(base, c.request);
            c.request = 0;
        }
        // Asked to be made anew (a seat in it is blocked): let go, and another one is made.
        if c.vehicle != 0
            && let Some(r) = REMAKE.lock().unwrap_or_else(|e| e.into_inner()).iter_mut().find(|r| r.0 == c.target.player && !r.2)
        {
            r.2 = true;
            if c.vehicle != in_ours && !c.adopted && car_alive(c) {
                delete_entity(base, c.vehicle);
            }
            c.vehicle = 0;
        }
        // Gone (the game removed it, or reused its slot): another one is made.
        if c.vehicle != 0 && (peek(c.vehicle, 8) != Some(c.class) || peek(c.vehicle + ENTITY_ID, 4) != Some(u64::from(c.id))) {
            tracing::info!(player = c.target.player, "multiplayer: a remote player's car went; another is made");
            c.vehicle = 0;
        }
        // A car of their model already where they are (ours, which we got out of while they
        // sat in it in their game): that one is theirs, so no copy is made on top of it.
        if c.vehicle == 0 && c.pending_ms == 0 {
            let here = live_vehicles(base).into_iter().find(|(v, _, _)| {
                !theirs.contains(v)
                    && *v != in_ours
                    && vehicle_model_hash(*v) == Some(c.target.hash)
                    && player_world(*v).is_some_and(|(p, _)| ((p[0] - c.target.pos[0]).powi(2) + (p[1] - c.target.pos[1]).powi(2)).sqrt() < ADOPT_CAR_M)
            });
            if let Some((v, id, class)) = here {
                (c.vehicle, c.id, c.class) = (v, id, class);
                c.adopted = true;
                drop_request(base, c.request);
                c.request = 0;
                theirs.push(v);
                tracing::info!(player = c.target.player, vehicle = format_args!("{v:#x}"), "multiplayer: a remote driver sits in a car already here (ours, or one left there); no copy is made");
            }
        }
        // Asked: the new vehicle of the model, when the game has made it (up to 5 s).
        if c.vehicle == 0 && c.pending_ms != 0 {
            let taken: Vec<usize> = theirs.clone();
            let made = live_vehicles(base)
                .into_iter()
                .find(|v| !c.before.contains(&(v.0, v.1)) && !taken.contains(&v.0) && peek(v.0 + 0x20, 8) == Some(c.info as u64));
            if let Some((v, id, class)) = made {
                theirs.push(v);
                (c.vehicle, c.id, c.class) = (v, id, class);
                // The spawner would remove it when it makes the next (another player's): it is
                // no longer the spawner's last vehicle.
                if let Some(last) = peek(base + CHEAT_VEHICLE_ID, 4)
                    && last as u32 == id
                {
                    // SAFETY: the spawner's own global (its code compared at load), set to "none"
                    // as the spawner itself does after it removes a vehicle.
                    unsafe { ((base + CHEAT_VEHICLE_ID) as *mut u32).write_volatile(id | 0x1_ffff) };
                }
                c.pending_ms = 0;
                c.before.clear();
                drop_request(base, c.request);
                c.request = 0;
                tracing::info!(player = c.target.player, hash = format_args!("{:#018x}", c.target.hash), asks = c.asks, vehicle = format_args!("{v:#x}"), "multiplayer: a car was made for a remote driver");
            } else if now.saturating_sub(c.pending_ms) > 5000 {
                tracing::info!(player = c.target.player, asks = c.asks, "multiplayer: the game made no car in 5 s; asking again");
                c.pending_ms = 0;
                c.before.clear();
            }
            continue;
        }
        if c.vehicle == 0 {
            if c.asks >= 30 || peek(base + SPAWN_BLOCKED, 1).unwrap_or(0) != 0 || !model_checks_ok() {
                continue;
            }
            if spawn_pool_free(base).is_some_and(|free| free <= 4) {
                continue;
            }
            // The model first: our own request held until the game has loaded it (the
            // spawner asks and lets go at once, so by itself it never gets a model in).
            if c.request == 0 {
                type Lookup = unsafe extern "system" fn(u64, *mut u32, u8) -> usize;
                let mut index = NO_MODEL;
                // SAFETY: the model registry's lookup (compared at load), as the spawner calls it.
                c.info = unsafe { game::<Lookup>(base, MODEL_LOOKUP)(c.target.hash, &mut index, 0) };
                if index & NO_MODEL == NO_MODEL {
                    if c.asks == 0 {
                        tracing::info!(player = c.target.player, hash = format_args!("{:#018x}", c.target.hash), "multiplayer: a remote driver's car model is not one this game has; no car");
                    }
                    c.asks = 30;
                    continue;
                }
                c.request = new_request();
                c.request_ms = now;
                type Request = unsafe extern "system" fn(usize, u32);
                // SAFETY: the game's model request (compared at load) into a handle of ours.
                unsafe { game::<Request>(base, MODEL_REQUEST)(c.request, index & NO_MODEL) };
            }
            type Ready = unsafe extern "system" fn(usize) -> u8;
            // SAFETY: the game's "is it loaded" on our held request (compared at load).
            let ready = unsafe { game::<Ready>(base, MODEL_REQUEST_READY)(c.request) } & 1 != 0;
            if !ready {
                if now.saturating_sub(c.request_ms) > 20_000 {
                    tracing::info!(player = c.target.player, hash = format_args!("{:#018x}", c.target.hash), "multiplayer: a remote driver's car model did not load in 20 s; asked again");
                    drop_request(base, c.request);
                    c.request = 0;
                    c.asks += 10;
                }
                continue;
            }
            if now.saturating_sub(c.asked_ms) < 500 {
                continue;
            }
            c.asked_ms = now;
            c.asks += 1;
            let before = live_vehicles(base);
            let free_before = spawn_pool_free(base);
            type Spawn = unsafe extern "system" fn(u64);
            // SAFETY: the game's cheat spawner (compared at load) with a model hash, as its cheats
            // call it, on the game's update with a player; the first calls ask for the model.
            unsafe { game::<Spawn>(base, SPAWN_VEHICLE)(c.target.hash) };
            c.pending_ms = now;
            c.before = before.iter().map(|b| (b.0, b.1)).collect();
            if c.asks <= 3 || c.asks % 10 == 0 {
                tracing::info!(
                    player = c.target.player,
                    hash = format_args!("{:#018x}", c.target.hash),
                    asks = c.asks,
                    free_before = ?free_before,
                    free_after = ?spawn_pool_free(base),
                    live_before = before.len(),
                    live_after = live_vehicles(base).len(),
                    pool = ?peek(base + SPAWN_POOL, 8).map(|p| format!("{p:#x}")),
                    "multiplayer: asked the game for a remote driver's car (its model may be loading)"
                );
            }
            continue;
        }
        let t = c.target;
        // Carried on at its velocity since the read (at most a quarter of a second).
        let ahead = t.at.elapsed().as_secs_f32().min(0.25);
        let mut position = [t.pos[0] + t.vel[0] * ahead, t.pos[1] + t.vel[1] * ahead, t.pos[2] + t.vel[2] * ahead, 0.0f32];
        // The height is the game's own (its physics sets the car on the ground here, which the
        // sender's height need not match: a car held at it floated), unless it is more than
        // [`CAR_HEIGHT_SLACK_M`] from the sender's (a jump, a bridge, a fall through).
        if let Some((now_at, _)) = player_world(c.vehicle)
            && (now_at[2] - position[2]).abs() < CAR_HEIGHT_SLACK_M
        {
            position[2] = now_at[2];
        }
        type Put = unsafe extern "system" fn(usize, *const [f32; 4], u8, u8, u8);
        // SAFETY: the game's placement (compared at load), as for the puppets, on a live vehicle
        // of the game's (checked above), on the game's update.
        unsafe { game::<Put>(base, PUT_PED)(c.vehicle, &position, 1, 1, 0) };
        for (row, v) in rows_for(t.heading, t.pitch, t.roll).iter().enumerate() {
            for (i, x) in v.iter().enumerate() {
                // SAFETY: the live vehicle's matrix rows (+0x40 right, +0x50 forward, +0x60 up).
                unsafe { ((c.vehicle + 0x40 + row * 0x10 + i * 4) as *mut f32).write_volatile(*x) };
            }
        }
    }
}

// ---- The multiplayer world sync: the clock, the weather and the wanted level ----

/// The session runs ([`world_sync`] was called): the world tick is due every [`WORLD_EVERY_MS`].
static WORLD_ON: AtomicBool = AtomicBool::new(false);
static WORLD_LAST: AtomicU64 = AtomicU64::new(0);
/// The local player's wanted level as the last world tick read it (-1: not read).
static LOCAL_WANTED: AtomicI32 = AtomicI32::new(-1);

/// What the session asks of this game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WorldWant {
    /// The session's clock (seconds into the day): this game's is moved to it when it is
    /// more than [`CLOCK_SLACK_S`] off.
    pub clock_s: Option<u32>,
    /// The session's weather (from, to): this game's is stepped to the same `to`.
    pub weather: Option<[u8; 2]>,
    /// A wanted level the local player is raised to when lower (0: none).
    pub wanted_at_least: u8,
}

static WORLD_WANT: std::sync::Mutex<WorldWant> = std::sync::Mutex::new(WorldWant { clock_s: None, weather: None, wanted_at_least: 0 });
/// Game seconds the clock may be off before it is moved (the game's minute is about two real seconds).
const CLOCK_SLACK_S: i64 = 240;

/// Hands the session's wishes to the game's update (the multiplayer thread, every read).
pub(crate) fn world_sync(want: WorldWant) {
    *WORLD_WANT.lock().unwrap_or_else(|e| e.into_inner()) = want;
    if !WORLD_ON.swap(true, Relaxed) {
        feed::set_cheat_ticking(true);
    }
}

/// The local player's wanted level, as the world tick last read it.
pub(crate) fn local_wanted() -> Option<u8> {
    u8::try_from(LOCAL_WANTED.load(Relaxed)).ok()
}

/// The game's clock (seconds into the day), read from its globals.
pub(crate) fn clock_now(base: usize) -> Option<u32> {
    let (h, m, s) = (peek(base + CLOCK_TIME, 4)? as u32, peek(base + CLOCK_TIME + 4, 4)? as u32, peek(base + CLOCK_TIME + 8, 4)? as u32);
    (h < 24 && m < 60 && s < 60).then_some(h * 3600 + m * 60 + s)
}

/// The game's weather forecast: the types "next weather" steps through (the byte list at
/// +0xa4 of [`WEATHER_TYPES`], its count the first dword; as that function reads them).
fn weather_cycle(base: usize) -> Option<Vec<u8>> {
    let count = peek(base + WEATHER_TYPES, 4)? as usize;
    if count == 0 || count > 256 {
        return None;
    }
    read(base + WEATHER_TYPES + 0xa4, count)
}

/// The weather types blended from and to.
pub(crate) fn weather_now(base: usize) -> Option<[u8; 2]> {
    let (from, to) = (peek(base + WEATHER_FROM, 4)?, peek(base + WEATHER_TO, 4)?);
    (from < 255 && to < 255).then_some([from as u8, to as u8])
}

/// The cheats' "a tick is due" flag, kept on while the multiplayer world sync runs.
fn set_ticking(on: bool) {
    feed::set_cheat_ticking(on || any_ticking() || mp_ticking());
}

fn cheat_allowed(kind: Cheat) -> bool {
    ALLOWED.get().is_some_and(|a| a.iter().any(|(c, r)| *c == kind && r.is_ok()))
}

/// The world tick's memory: what was last asked, so each change is acted on (and said) once.
#[derive(Default)]
struct WorldDone {
    clock_at_ms: u64,
    weather_target: Option<u8>,
    weather_steps: u32,
    /// The session's weather was reached once: left to the game until it asks another.
    weather_reached: bool,
    wanted_at_ms: u64,
}

/// On the game's update: the local wanted level read; the clock, the weather and the
/// wanted level brought to what the session asks.
fn world_tick(base: usize) {
    static DONE: std::sync::Mutex<WorldDone> =
        std::sync::Mutex::new(WorldDone { clock_at_ms: 0, weather_target: None, weather_steps: 0, weather_reached: false, wanted_at_ms: 0 });
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    let want = *WORLD_WANT.lock().unwrap_or_else(|e| e.into_inner());
    let now_ms = millis_since_start();
    let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    if ped != 0 && VEHICLE_HASH_AT.get().is_none() {
        let _ = VEHICLE_HASH_AT.set(find_vehicle_hash_at(base));
    }
    let wanted = if ped != 0 && cheat_allowed(Cheat::WantedUp) { wanted_level(base, ped) } else { None };
    let was = LOCAL_WANTED.swap(wanted.unwrap_or(-1), Relaxed);
    if was != wanted.unwrap_or(-1) {
        tracing::info!(was, now = ?wanted, "multiplayer: the local wanted level changed");
    }
    // The clock: moved when it is off by more than the slack, at most every 5 s.
    if let (Some(target), Some(now)) = (want.clock_s, clock_now(base))
        && cheat_allowed(Cheat::SetHour(0))
        && now_ms.saturating_sub(done.clock_at_ms) >= 5000
    {
        let off = (i64::from(target) - i64::from(now) + 86_400 + 43_200).rem_euclid(86_400) - 43_200;
        if off.abs() > CLOCK_SLACK_S {
            done.clock_at_ms = now_ms;
            type Advance = unsafe extern "system" fn(u32, u32, u32);
            // SAFETY: the game's own clock function (its bytes compared at load), as the
            // hour cheat calls it, on the game's update.
            unsafe { game::<Advance>(base, ADVANCE_CLOCK)(target / 3600, target / 60 % 60, target % 60) };
            tracing::info!(
                was = format_args!("{:02}:{:02}", now / 3600, now / 60 % 60),
                session = format_args!("{:02}:{:02}", target / 3600, target / 60 % 60),
                now = ?clock_now(base).map(|c| format!("{:02}:{:02}", c / 3600, c / 60 % 60)),
                "multiplayer: the clock was set to the session's"
            );
        }
    }
    // The weather: the game's own "next weather" stepped (once a tick) until it goes to
    // the session's; given up after 24 steps for a weather it never reaches.
    if let (Some([_, to]), Some([_, now_to]), Some(cycle)) = (want.weather, weather_now(base), weather_cycle(base))
        && cheat_allowed(Cheat::NextWeather)
    {
        if done.weather_target != Some(to) {
            done.weather_target = Some(to);
            done.weather_steps = 0;
            done.weather_reached = now_to == to;
            if !cycle.contains(&to) && now_to != to {
                tracing::info!(to, ?cycle, "multiplayer: the session's weather is not in this game's forecast; left as it is");
            }
        }
        // (Only toward a weather the forecast has: stepping goes round it, so at most its length.)
        let limit = cycle.len() as u32 + 1;
        // (Once reached it is left alone: the game moves its forecast on by itself, and
        // stepping again would fight it, the weather flickering.)
        if now_to != to && !done.weather_reached && cycle.contains(&to) && done.weather_steps < limit {
            done.weather_steps += 1;
            type Step = unsafe extern "system" fn();
            // SAFETY: the game's own weather step (compared at load), as its cheat calls it.
            unsafe { game::<Step>(base, NEXT_WEATHER)() };
            let after = weather_now(base);
            if after.is_some_and(|w| w[1] == to) {
                done.weather_reached = true;
                tracing::info!(to, steps = done.weather_steps, "multiplayer: the weather was set to the session's");
            } else if done.weather_steps == limit {
                tracing::info!(to, now = ?after, "multiplayer: the session's weather was not reached by stepping; left as it is");
            }
        }
    }
    // The wanted level: raised to a nearby player's (shared wanted), at most every 3 s.
    if let Some(level) = wanted
        && ped != 0
        && i32::from(want.wanted_at_least) > level
        && cheat_allowed(Cheat::ClearWanted)
        && now_ms.saturating_sub(done.wanted_at_ms) >= 3000
    {
        done.wanted_at_ms = now_ms;
        type SetWanted = unsafe extern "system" fn(usize, i32, u8, u8, u8);
        // SAFETY: the game's own set-wanted function (compared at load), as its clear
        // cheat calls it, with a level instead of 0.
        unsafe { game::<SetWanted>(base, SET_WANTED)(ped, i32::from(want.wanted_at_least), 1, 1, 1) };
        tracing::info!(was = level, asked = want.wanted_at_least, now = ?wanted_level(base, ped), "multiplayer: wanted level shared from a nearby player");
    }
}

/// A closure as the game's task queue / async callbacks take it.
#[repr(C)]
struct Closure {
    data: *const u8,
    invoke: usize,
    manage: usize,
    finish: usize,
}

fn queue(base: usize, cheat: Cheat) {
    tracing::info!(cheat = cheat.label(), thread = crate::title_settings::thread_id(), "title cheats: handed to the game's task queue");
    feed::cheat_outcome(cheat, Outcome::Waiting, "Handed to the game's update; waiting for it to run.".to_owned());
    let ticket = stash_cheat(cheat);
    hand_to_game(base, ticket);
}

fn hand_to_game(base: usize, ticket: u32) {
    let closure = Closure {
        data: (&ticket as *const u32).cast(),
        invoke: run as *const () as usize,
        manage: base + COPY_U32,
        finish: base + NOTHING,
    };
    type RunInPhase = unsafe extern "system" fn(i32, *const Closure);
    // SAFETY: verified at load; copies the 4-byte capture before returning.
    unsafe {
        game::<RunInPhase>(base, RUN_IN_PHASE)(PHASE, &closure);
    }
}

extern "system" fn run(ticket: *const u32) {
    // SAFETY: the capture the queue copied from ours.
    let ticket = unsafe { ticket.read() };
    let base = BASE.load(Relaxed);
    if ticket == PULL_TICK {
        // (A panic must not unwind into the game's code.)
        let _ = std::panic::catch_unwind(|| pull_tick(base));
        return;
    }
    if ticket == CAR_TICK {
        CAR_QUEUED.store(false, Relaxed);
        // (A panic must not unwind into the game's code.)
        let _ = std::panic::catch_unwind(|| car_tick(base));
        return;
    }
    if ticket == WORLD_TICK {
        // (A panic must not unwind into the game's code.)
        let _ = std::panic::catch_unwind(|| world_tick(base));
        return;
    }
    if ticket == TICK_SENTINEL {
        let _ = std::panic::catch_unwind(|| periodic_tick(base));
        return;
    }
    let Some(cheat) = take_stashed(ticket) else { return };
    let done = std::panic::catch_unwind(|| apply(base, cheat)).unwrap_or_else(|_| Err("a panic in our code".to_owned()));
    match done {
        Ok(text) => {
            tracing::info!(cheat = cheat.label(), what = %text, "title cheats: made by the game");
            feed::cheat_outcome(cheat, Outcome::Applied, text);
        }
        Err(why) => {
            tracing::info!(cheat = cheat.label(), why = %why, "title cheats: not made");
            feed::cheat_outcome(cheat, Outcome::Refused, why);
        }
    }
}

type Entity = unsafe extern "system" fn(usize);
type EntityToComponent = unsafe extern "system" fn(u32) -> usize;

unsafe fn game<T: Copy>(base: usize, at: usize) -> T {
    // SAFETY: by the caller; `T` is a function pointer type.
    unsafe { std::mem::transmute_copy::<usize, T>(&(base + at)) }
}

fn wanted_level(base: usize, ped: usize) -> Option<i32> {
    let id = peek(ped + ENTITY_ID, 4)? as u32;
    let component = unsafe { game::<EntityToComponent>(base, WANTED_OF)(id) };
    (component != 0).then(|| peek(component + WANTED_LEVEL, 4).map(|v| v as i32)).flatten()
}

fn health(base: usize, ped: usize) -> Option<(f32, f32)> {
    type HealthOf = unsafe extern "system" fn(usize, u8) -> usize;
    let component = unsafe { game::<HealthOf>(base, HEALTH_OF)(ped, 0) };
    if component == 0 {
        return None;
    }
    let f = |at: usize| peek(component + at, 4).map(|v| f32::from_bits(v as u32));
    Some((f(0x40)?, f(0x38)?))
}

fn repair_vehicle_ptr(base: usize, vehicle: usize) -> Result<usize, String> {
    unsafe { game::<Entity>(base, REPAIR_VEHICLE)(vehicle) };
    let id = peek(vehicle + ENTITY_ID, 4).ok_or("the vehicle cannot be read")? as u32;
    let parts = unsafe { game::<EntityToComponent>(base, VEHICLE_PARTS)(id) };
    let count = if parts == 0 { 0 } else { peek(parts + 0xc4, 4).unwrap_or(0) as usize };
    let list = if count == 0 { 0 } else { peek(parts + 0xc8, 8).unwrap_or(0) as usize };
    if list != 0 {
        for i in 0..count {
            unsafe { game::<Entity>(base, REPAIR_PART)(list + i * 0x14) };
        }
    }
    Ok(if list != 0 { count } else { 0 })
}

fn apply(base: usize, cheat: Cheat) -> Result<String, String> {
    let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    let needs_ped = !matches!(
        cheat,
        Cheat::NextWeather
            | Cheat::SetWeather { .. }
            | Cheat::SetHour(_)
            | Cheat::SetTime { .. }
            | Cheat::FreezeTime(_)
            | Cheat::GodMode(false)
            | Cheat::NeverWanted(false)
            | Cheat::VehicleGodMode(false)
            | Cheat::RefreshCatalogs
    );
    if ped == 0 && needs_ped {
        return Err("No player in the world yet (the game's player pointer is empty).".to_owned());
    }
    match cheat {
        Cheat::Heal => {
            let id = peek(ped + ENTITY_ID, 4).ok_or("the player cannot be read")? as u32;
            type Guard = unsafe extern "system" fn(u32) -> u8;
            if unsafe { game::<Guard>(base, HEAL_GUARD)(id) } & 1 != 0 {
                return Err("The game does not heal the player now (dead, or a state it keeps).".to_owned());
            }
            let before = health(base, ped);
            unsafe { game::<Entity>(base, REFILL_HEALTH)(ped) };
            Ok(match (before, health(base, ped)) {
                (Some((was, _)), Some((now, most))) => format!("Health {was:.0} -> {now:.0} (max {most:.0})."),
                _ => "Refilled health.".to_owned(),
            })
        }
        Cheat::ClearWanted => {
            let before = wanted_level(base, ped);
            type SetWanted = unsafe extern "system" fn(usize, i32, u8, u8, u8);
            unsafe { game::<SetWanted>(base, SET_WANTED)(ped, 0, 1, 1, 1) };
            match (before, wanted_level(base, ped)) {
                (Some(was), Some(0)) => Ok(format!("Wanted level {was} -> 0.")),
                (_, Some(now)) => Err(format!("Wanted level {now} (clearing).")),
                _ => Ok("Cleared wanted level.".to_owned()),
            }
        }
        Cheat::WantedUp | Cheat::WantedDown => {
            let before = wanted_level(base, ped);
            let at = if cheat == Cheat::WantedUp { WANTED_UP } else { WANTED_DOWN };
            unsafe { game::<Entity>(base, at)(ped) };
            match (before, wanted_level(base, ped)) {
                (Some(was), Some(now)) if was != now => Ok(format!("Wanted level {was} -> {now}.")),
                (Some(was), Some(_)) => Err(format!("Wanted level stays {was}.")),
                _ => Ok("Updated wanted level.".to_owned()),
            }
        }
        Cheat::NeverWanted(on) => {
            NEVER_WANTED.store(on, Relaxed);
            feed::set_never_wanted(on);
            sync_ticking();
            if on && ped != 0 {
                type SetWanted = unsafe extern "system" fn(usize, i32, u8, u8, u8);
                unsafe { game::<SetWanted>(base, SET_WANTED)(ped, 0, 1, 1, 1) };
            }
            Ok(if on { "Never wanted enabled.".to_owned() } else { "Never wanted disabled.".to_owned() })
        }
        Cheat::RepairVehicle => {
            let vehicle = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
            if vehicle == 0 {
                return Err("No current vehicle.".to_owned());
            }
            let parts = repair_vehicle_ptr(base, vehicle)?;
            Ok(format!("Repaired vehicle ({parts} parts)."))
        }
        Cheat::VehicleGodMode(on) => {
            VEH_GOD.store(on, Relaxed);
            feed::set_vehicle_god_mode(on);
            sync_ticking();
            if on {
                let vehicle = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
                if vehicle != 0 {
                    let _ = repair_vehicle_ptr(base, vehicle);
                }
            }
            Ok(if on { "Vehicle god mode enabled.".to_owned() } else { "Vehicle god mode disabled.".to_owned() })
        }
        Cheat::FlipVehicle => flip_vehicle(base),
        Cheat::DeleteVehicle => delete_vehicle(base),
        Cheat::WarpIntoLastVehicle => warp_into_last_vehicle(base, ped),
        Cheat::NextWeather => {
            let types = || Some((peek(base + WEATHER_FROM, 4)? as u32, peek(base + WEATHER_TO, 4)? as u32));
            let before = types();
            type Step = unsafe extern "system" fn();
            unsafe { game::<Step>(base, NEXT_WEATHER)() };
            refresh_weather_catalog(base);
            Ok(match (before, types()) {
                (Some(was), Some(now)) => format!("Weather {}/{} -> {}/{}.", was.0, was.1, now.0, now.1),
                _ => "Cycled to next weather.".to_owned(),
            })
        }
        Cheat::SetWeather { index, lock } => set_weather_immediate(base, index, lock),
        Cheat::SetHour(hour) => set_clock_time(base, hour, 0, true),
        Cheat::SetTime { hour, minute } => set_clock_time(base, hour, minute, false),
        Cheat::FreezeTime(on) => freeze_time(base, on),
        Cheat::SpawnVehicle { hash, warp_in } => spawn_vehicle_by_hash(base, ped, hash, warp_in),
        Cheat::AddCash => add_cash(base),
        Cheat::SpawnTestPed => ask_test_spawn(),
        Cheat::PullPed => pull_ped(base, ped),
        Cheat::GodMode(on) => {
            GOD.store(on, Relaxed);
            feed::set_god_mode(on);
            sync_ticking();
            if !on {
                return Ok(format!("God mode off ({} refills while on).", GOD_REFILLS.load(Relaxed)));
            }
            GOD_REFILLS.store(0, Relaxed);
            Ok(match health(base, ped) {
                Some((now, most)) => format!("God mode on ({now:.0}/{most:.0} HP)."),
                None => "God mode on.".to_owned(),
            })
        }
        Cheat::EquipClothing { hash, is_outfit } => equip_clothing(base, ped, hash, is_outfit),
        Cheat::RemoveClothing { hash, is_outfit } => remove_clothing(base, ped, hash, is_outfit),
        Cheat::RefreshCatalogs => Ok(refresh_all_catalogs(base, true)),
    }
}

fn periodic_tick(base: usize) {
    let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    // Auto-populate live catalogs once the world / player is loaded (and refresh
    // wardrobe automatically if the player switches between Jason & Lucia!).
    let now_ms = millis_since_start();
    let ped_model = if ped != 0 {
        peek(ped + 0x20, 8)
            .filter(|&mi| mi != 0)
            .and_then(|mi| peek(mi as usize + 0x60, 8))
            .unwrap_or(0)
    } else {
        0
    };
    let switched_char = ped_model != 0 && ped_model != LAST_PED_MODEL_HASH.load(Relaxed);
    if (!CATALOGS_LOADED.load(Relaxed) || switched_char)
        && now_ms.saturating_sub(LAST_CATALOG_CHECK_MS.load(Relaxed)) >= 1500
    {
        LAST_CATALOG_CHECK_MS.store(now_ms, Relaxed);
        if let Some(allowed) = ALLOWED.get()
            && is_allowed(allowed, Cheat::RefreshCatalogs).is_ok()
        {
            let _ = refresh_all_catalogs(base, false);
        }
    }

    if GOD.load(Relaxed) && ped != 0 {
        if let Some(id) = peek(ped + ENTITY_ID, 4) {
            type Guard = unsafe extern "system" fn(u32) -> u8;
            if unsafe { game::<Guard>(base, HEAL_GUARD)(id as u32) } & 1 == 0
                && let Some((was, most)) = health(base, ped)
                && was < most
            {
                unsafe { game::<Entity>(base, REFILL_HEALTH)(ped) };
                let n = GOD_REFILLS.fetch_add(1, Relaxed) + 1;
                let now = health(base, ped).map_or(f32::NAN, |h| h.0);
                if now_ms.saturating_sub(GOD_LOGGED.load(Relaxed)) >= 10_000 {
                    GOD_LOGGED.store(now_ms, Relaxed);
                    tracing::info!(refills = n, was, now, most, "title cheats: god mode refilled health");
                }
                feed::cheat_outcome(Cheat::GodMode(true), Outcome::Applied, format!("God mode on ({n} refills, {now:.0}/{most:.0} HP)."));
            }
        }
    }

    if NEVER_WANTED.load(Relaxed) && ped != 0 {
        if wanted_level(base, ped).is_some_and(|w| w > 0) {
            type SetWanted = unsafe extern "system" fn(usize, i32, u8, u8, u8);
            unsafe { game::<SetWanted>(base, SET_WANTED)(ped, 0, 1, 1, 1) };
        }
    }

    if VEH_GOD.load(Relaxed) {
        let vehicle = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
        if vehicle != 0 {
            let _ = repair_vehicle_ptr(base, vehicle);
        }
    }
}

// ---------------------------------------------------------------------------
// Weather & Clock
// ---------------------------------------------------------------------------

fn set_weather_immediate(base: usize, index: u32, lock: bool) -> Result<String, String> {
    let count = peek(base + WEATHER_COUNT, 4).unwrap_or(0) as u32;
    if count == 0 || index >= count {
        return Err(format!("Weather index {index} out of range (table has {count} entries)."));
    }
    type SetImmediate = unsafe extern "system" fn(u32, u32);
    // SAFETY: verified at load; flags bit 0 = lock weather.
    unsafe { game::<SetImmediate>(base, WEATHER_SET_IMMEDIATE)(index, u32::from(lock)) };
    refresh_weather_catalog(base);
    let label = feed::weathers()
        .entries
        .iter()
        .find(|e| e.index == index)
        .map(|e| e.name.clone())
        .unwrap_or_else(|| format!("Weather #{index}"));
    Ok(format!("Weather set to {label}{}.", if lock { " (locked)" } else { "" }))
}

fn set_clock_time(base: usize, hour: u8, minute: u8, advance_day: bool) -> Result<String, String> {
    let h = u32::from(hour % 24);
    let m = u32::from(minute % 60);
    let clock = || Some((peek(base + CLOCK_TIME, 4)? as u32, peek(base + CLOCK_TIME + 4, 4)? as u32));
    let before = clock();
    type SetClock = unsafe extern "system" fn(u32, u32, u32);
    let target = if advance_day { ADVANCE_CLOCK } else { SET_CLOCK_EXACT };
    unsafe { game::<SetClock>(base, target)(h, m, 0) };
    match (before, clock()) {
        (Some(was), Some(now)) => Ok(format!("Clock {:02}:{:02} -> {:02}:{:02}.", was.0, was.1, now.0, now.1)),
        _ => Ok(format!("Clock set to {:02}:{:02}.", h, m)),
    }
}

fn freeze_time(base: usize, on: bool) -> Result<String, String> {
    // SAFETY: verified `CLOCK_UPDATE` checks `g_bClockPaused` at `base + CLOCK_PAUSED` (1 byte).
    let ptr = (base + CLOCK_PAUSED) as *mut u8;
    if peek(base + CLOCK_PAUSED, 1).is_none() {
        return Err("Clock pause byte is not readable.".to_owned());
    }
    unsafe { std::ptr::write_volatile(ptr, u8::from(on)) };
    feed::set_freeze_time(on);
    Ok(if on { "Time frozen.".to_owned() } else { "Time resumed.".to_owned() })
}

// ---------------------------------------------------------------------------
// Fixed Grounded Non-Frozen Vehicle Spawner + Spawn in Vehicle + Utilities
// ---------------------------------------------------------------------------

/// The request the ped spawn reads, as the game's own player builder fills it
/// (`+0x2363a00`), but not for the player: zeroed, then the game's default
/// initialisers, then its fields. Aligned, as the game's code moves it by 16/32 bytes.
#[repr(C, align(32))]
struct PedRequest([u8; 0x200]);

/// A position the ped spawn reads (three floats, a fourth of padding).
#[repr(C, align(16))]
struct Position([f32; 4]);

/// The player's world position and forward vector: the ped's cell-local position
/// (ped+0x70) on its cell (the packed word at +0x7c: x low, y high, 32 m each).
fn player_world(ped: usize) -> Option<([f32; 3], [f32; 3])> {
    let f = |at: usize| peek(ped + at, 4).map(|v| f32::from_bits(v as u32));
    let cell = peek(ped + 0x7c, 4)? as u32;
    let (cx, cy) = (f32::from(cell as u16 as i16), f32::from((cell >> 16) as u16 as i16));
    let pos = [cx * CELL_M + f(0x70)?, cy * CELL_M + f(0x74)?, f(0x78)?];
    let fwd = [f(0x50)?, f(0x54)?, f(0x58)?];
    (pos.iter().chain(&fwd).all(|v| v.is_finite())).then_some((pos, fwd))
}

/// The story character's model the swapped spawn uses by default ([`SwapOptions`]).
const STORY_MODEL: u32 = 4654;

static TEST_PEDS: AtomicUsize = AtomicUsize::new(0);
/// A test ped is asked for and waits for the game's own next ped spawn (the hook,
/// `victory_loader::spawn_hook`, runs [`spawn_point`] there).
static SPAWN_PENDING: AtomicBool = AtomicBool::new(false);

/// The Cheats tab's click: the ped is not made here, on whichever thread ran the
/// closure (a first try did, with the game's complete spawn, and crashed the game),
/// but inside the game's own next ped spawn, as one more of its pedestrians.
fn ask_test_spawn() -> Result<String, String> {
    if victory_loader::spawn_hook::hooked() != Some(Ok(())) {
        return Err("The hook in the game's ped spawn is not in place (it is installed at the start, with VICTORY_MP_SPAWNTEST=1; the log says why if it failed).".to_owned());
    }
    if TEST_PEDS.load(Relaxed) as u32 >= TEST_PEDS_MAX {
        return Err(format!("Already made {TEST_PEDS_MAX} test peds this run (restart the game for more)."));
    }
    let opts = SwapOptions::load();
    if !opts.old && opts.mode != "pos" {
        // The model's variation assets asked for now, on the game's update, so that they are in
        // by the time the swapped spawn builds the ped from them.
        let base = BASE.load(Relaxed);
        let index = if opts.index != 0 { opts.index } else { own_model(base, opts.model)?.1 };
        let desc: &'static Descriptor = Box::leak(Box::new(descriptor_for(base, index, &opts)));
        *PREPARED.lock().unwrap_or_else(|e| e.into_inner()) = Some((index, std::ptr::from_ref(desc) as usize, std::time::Instant::now()));
        tracing::info!(model_index = index & NO_MODEL, wait_s = opts.wait, model_loaded = model_loaded(base, index), ready = variation_ready(base, index, desc), "title cheats: the model's variation assets asked for; the swap waits for them");
    }
    SPAWN_PENDING.store(true, Relaxed);
    tracing::info!("title cheats: a test ped waits for the game's next ped spawn");
    Ok("Waiting for the game's own next ped spawn (a pedestrian appearing near you); the ped is made there. Stand where people walk.".to_owned())
}

/// The model index and the variation descriptor asked for at the SPAWN press, and when.
static PREPARED: std::sync::Mutex<Option<(u32, usize, std::time::Instant)>> = std::sync::Mutex::new(None);

/// Whether the assets asked for at the press have had their time (`wait=`).
/// And whether the game says they are in (`+0x32ac60`): a ped built before they were had no
/// body (2026-12-03: every story character made with "ready=false" was invisible, the ones with
/// "ready=true" were drawn). Not in after 20 s: the assets are asked for again.
fn prepared_ready(opts: &SwapOptions) -> bool {
    if opts.old || opts.mode == "pos" {
        return true;
    }
    let mut prepared = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
    let Some((index, desc, at)) = *prepared else { return false };
    if at.elapsed().as_secs_f32() < opts.wait {
        return false;
    }
    let base = BASE.load(Relaxed);
    // SAFETY: a descriptor leaked when it was asked for, never freed.
    if variation_ready(base, index, unsafe { &*(desc as *const Descriptor) }) {
        return true;
    }
    if at.elapsed() > Duration::from_secs(20) {
        let fresh: &'static Descriptor = Box::leak(Box::new(descriptor_for(base, index, opts)));
        *prepared = Some((index, std::ptr::from_ref(fresh) as usize, std::time::Instant::now()));
        tracing::info!(model_index = index & NO_MODEL, model_loaded = model_loaded(base, index), "title cheats: the model's variation assets were not in after 20 s; asked for again");
    }
    false
}

/// What the game's ped spawns look like, for finding which are on foot and which are not (the
/// first 400 of a run; `VICTORY_MP_LOG_SPAWNS=0` leaves it out): the model index and its flag
/// bits, the third argument, and the request's fields the spawn reads.
fn log_spawn(saved: *mut usize) {
    static LOGGED: AtomicUsize = AtomicUsize::new(0);
    static OFF: OnceLock<bool> = OnceLock::new();
    if saved.is_null() || *OFF.get_or_init(|| std::env::var("VICTORY_MP_LOG_SPAWNS").is_ok_and(|v| v.trim() == "0")) {
        return;
    }
    // SAFETY: the stub's saved registers (r9 r8 rdx rcx in memory order).
    let (request, r8, descriptor, model) = unsafe { (saved.read(), saved.add(1).read(), saved.add(2).read(), saved.add(3).read() as u32) };
    note_spawn(request);
    if LOGGED.fetch_add(1, Relaxed) >= 400 {
        return;
    }
    // Above the four saved registers is the spawn's return address: who in the game asked
    // for this ped (the story characters' creation is the path to copy).
    // SAFETY: the stub's frame: the call into the patched function pushed it just above.
    let caller = unsafe { saved.add(4).read() }.wrapping_sub(BASE.load(Relaxed));
    // A rough trace: the words on the stack above that point into the image's code (return
    // addresses, mostly), the first eight.
    let base = BASE.load(Relaxed);
    let trace: Vec<String> = (5..160)
        // SAFETY: the stack of the thread running this, above our frame, well within it.
        .map(|i| unsafe { saved.add(i).read() })
        .filter(|w| *w > base + 0x1000 && *w < base + 0x0800_0000)
        .take(8)
        .map(|w| format!("+{:#x}", w - base))
        .collect();
    let at = |off: usize, n: usize| peek(request + off, n).unwrap_or(u64::MAX);
    let desc = (0..12).map(|i| peek(descriptor + i, 1).unwrap_or(0) as u8).collect::<Vec<_>>();
    let f = |off: usize| f32::from_bits(at(off, 4) as u32);
    tracing::info!(
        model = model & NO_MODEL,
        flags = model >> 22,
        caller = format_args!("+{caller:#x}"),
        trace = %trace.join(" "),
        r8 = format_args!("{r8:#x}"),
        kind = at(0, 2),
        b8 = at(8, 1),
        b9 = at(9, 1),
        b60 = at(0x60, 1),
        b62 = at(0x62, 1),
        b63 = at(0x63, 1),
        b6f = at(0x6f, 1),
        w74 = format_args!("{:#x}", at(0x74, 4)),
        w78 = format_args!("{:#x}", at(0x78, 4)),
        b94 = at(0x94, 1),
        w164 = format_args!("{:#x}", at(0x164, 4)),
        x = f(0x40),
        y = f(0x44),
        z = f(0x48),
        ?desc,
        "title cheats: ped spawn"
    );
}

/// What a spawn asked for, by the request's fields that may tell a ped that stands (a scenario:
/// a phone, a smoke) from one that walks: its kind word, its type and behaviour bytes, whether it
/// was made for a slot (`+0x78` set) and the word at `+0x164`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct SpawnKey {
    kind: u16,
    b8: u8,
    b9: u8,
    slot: bool,
    w164: u32,
}

/// The spawns of the last seconds (when, where, what), for [`spawn_census`] to find the ped each
/// made, and the peds followed for 10 s after (address, id, start, what, when).
static SPAWN_RING: std::sync::Mutex<Vec<(std::time::Instant, [f32; 3], SpawnKey)>> = std::sync::Mutex::new(Vec::new());

fn note_spawn(request: usize) {
    if request == 0 {
        return;
    }
    let at = |off: usize, n: usize| peek(request + off, n).unwrap_or(0);
    let f = |off: usize| f32::from_bits(at(off, 4) as u32);
    let key = SpawnKey {
        kind: at(0, 2) as u16,
        b8: at(8, 1) as u8,
        b9: at(9, 1) as u8,
        slot: at(0x78, 4) as u32 != u32::MAX,
        w164: at(0x164, 4) as u32,
    };
    let mut ring = SPAWN_RING.lock().unwrap_or_else(|e| e.into_inner());
    ring.retain(|(t, _, _)| t.elapsed() < Duration::from_secs(6));
    if ring.len() < 400 {
        ring.push((std::time::Instant::now(), [f(0x40), f(0x44), f(0x48)], key));
    }
}

/// Once a second, from the multiplayer mod's thread: new peds are matched to the spawn that made
/// them (within 3 m of its position, within 6 s), followed for 10 s, and how far they went is
/// added up by what their spawn asked for; every 60 s the table is logged ("which spawns
/// stand"). `VICTORY_MP_SPAWN_CENSUS=0` leaves it out.
pub(crate) fn spawn_census() {
    use std::collections::HashMap;
    struct Census {
        last: Option<std::time::Instant>,
        logged: Option<std::time::Instant>,
        seen: std::collections::HashSet<u32>,
        follow: HashMap<u32, (usize, [f32; 3], SpawnKey, std::time::Instant, f32)>,
        table: HashMap<SpawnKey, (u32, f32, u32)>,
        new_peds: u32,
        matched: u32,
        nearest: f32,
    }
    static STATE: std::sync::Mutex<Option<Census>> = std::sync::Mutex::new(None);
    static OFF: OnceLock<bool> = OnceLock::new();
    if *OFF.get_or_init(|| std::env::var("VICTORY_MP_SPAWN_CENSUS").is_ok_and(|v| v.trim() == "0")) {
        return;
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let st = guard.get_or_insert_with(|| Census { last: None, logged: Some(std::time::Instant::now()), seen: Default::default(), follow: HashMap::new(), table: HashMap::new(), new_peds: 0, matched: 0, nearest: f32::MAX });
    if st.last.is_some_and(|l| l.elapsed() < Duration::from_secs(1)) {
        return;
    }
    st.last = Some(std::time::Instant::now());
    let base = BASE.load(Relaxed);
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    let (Some(pool), class) = (peek(base + PED_POOL, 8).map(|p| p as usize), peek(player, 8)) else { return };
    let (Some(storage), Some(elem), Some(capacity)) = (peek(pool, 8).map(|v| v as usize), peek(pool + 8, 4).map(|v| v as usize), peek(pool + 0xc, 4).map(|v| v as usize)) else { return };
    if player == 0 || storage == 0 || elem == 0 || elem > 0x10000 || capacity > 100_000 {
        return;
    }
    let ring = SPAWN_RING.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for i in 0..capacity {
        let p = storage + i * elem;
        if p == player || peek(p, 8) != class {
            continue;
        }
        let id = peek(p + ENTITY_ID, 4).unwrap_or(0) as u32;
        if id == 0 || !st.seen.insert(id) {
            continue;
        }
        let Some((at, _)) = player_world(p) else { continue };
        st.new_peds += 1;
        for (_, s, _) in &ring {
            st.nearest = st.nearest.min(((s[0] - at[0]).powi(2) + (s[1] - at[1]).powi(2)).sqrt());
        }
        if let Some((_, _, key)) = ring.iter().find(|(_, s, _)| ((s[0] - at[0]).powi(2) + (s[1] - at[1]).powi(2)).sqrt() < 3.0) {
            st.follow.insert(id, (p, at, *key, std::time::Instant::now(), 0.0));
            st.matched += 1;
        }
    }
    if st.seen.len() > 20_000 {
        st.seen.clear();
    }
    // Followed ones: the farthest they got from where they appeared, over 10 s.
    let mut done = Vec::new();
    for (id, (p, start, key, since, far)) in st.follow.iter_mut() {
        let alive = peek(*p, 8) == class && peek(*p + ENTITY_ID, 4).unwrap_or(0) as u32 == *id;
        if let Some((at, _)) = alive.then(|| player_world(*p)).flatten() {
            *far = far.max(((at[0] - start[0]).powi(2) + (at[1] - start[1]).powi(2)).sqrt());
        }
        if !alive || since.elapsed() >= Duration::from_secs(10) {
            done.push((*id, *key, *far, alive));
        }
    }
    for (id, key, far, alive) in done {
        st.follow.remove(&id);
        if alive {
            static SAID: AtomicUsize = AtomicUsize::new(0);
            if SAID.fetch_add(1, Relaxed) < 60 {
                tracing::info!(id = format_args!("{id:#x}"), far_m = far, b8 = key.b8, b9 = key.b9, kind = key.kind, "title cheats: spawn census: a followed ped");
            }
            let e = st.table.entry(key).or_insert((0, 0.0, 0));
            e.0 += 1;
            e.1 += far;
            e.2 += u32::from(far < 1.0);
        }
    }
    if st.logged.is_some_and(|l| l.elapsed() >= Duration::from_secs(60)) {
        st.logged = Some(std::time::Instant::now());
        tracing::info!(new_peds = st.new_peds, matched = st.matched, nearest_spawn_m = st.nearest, ring = ring.len(), following = st.follow.len(), kinds = st.table.len(), "title cheats: spawn census, the last 60 s");
        (st.new_peds, st.matched, st.nearest) = (0, 0, f32::MAX);
        let mut rows: Vec<_> = st.table.iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.0));
        for (k, (n, sum, still)) in rows.iter().take(25) {
            tracing::info!(
                kind = k.kind, b8 = k.b8, b9 = k.b9, slot = k.slot, w164 = format_args!("{:#x}", k.w164),
                peds = n, avg_m = sum / *n as f32, stood = still,
                "title cheats: spawn census: how far peds of this spawn got in 10 s"
            );
        }
    }
}

/// The game's ped spawn (`+0xdc3fb0`) was called, on its thread, in its own spawn
/// context (`victory_loader::spawn_hook`): with a test ped asked for, it is made now, once.
/// Only an atomic load otherwise (the game spawns pedestrians often).
pub(crate) fn spawn_point(saved: *mut usize) {
    log_spawn(saved);
    if RELEASE_PENDING.swap(false, Relaxed) {
        release_requests(BASE.load(Relaxed));
    }
    if !SPAWN_PENDING.load(Relaxed) {
        return;
    }
    thread_local! {
        static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    // Our own spawn calls the game's, which comes back here: let it through.
    if INSIDE.with(|i| i.replace(true)) {
        return;
    }
    // The spawn's third argument is non-null when the ped is made for something (2026-12-02: the
    // swapped ped was a driver, in a car 54 m away): the swap waits for one made on foot.
    let opts = SwapOptions::live();
    let on_foot = saved.is_null() || opts.old || !opts.foot || {
        // SAFETY: the stub's saved registers (r9 r8 rdx rcx in memory order).
        unsafe {
            // A ped made for a vehicle seat or the like has its request's +0x78 set (the game
            // writes it to the ped's +0xf8); an ordinary walker's is -1 (2026-12-02: the three
            // swapped peds with it set were car occupants that were gone within seconds, the
            // one with -1 walked about next to the player for as long as it was watched).
            let request = saved.read();
            let seat_word = peek(request + 0x78, 4).unwrap_or(0) as u32;
            if SWAP_WANT_DRIVER.load(Relaxed) {
                // A remote driver's stand-in: one the game makes sitting in a car of its traffic
                // (the spawn census: kinds 3, 9 and 22 with the seat word set cover tens of metres
                // in seconds; 16 with it set stays put, sitting on a bench or the like).
                request != 0 && seat_word != 0xffff_ffff && [3u8, 9, 22].contains(&(peek(request + 8, 1).unwrap_or(0) as u8))
            } else {
                request != 0
                    && seat_word == 0xffff_ffff
                    && (opts.types.is_empty() || opts.types.contains(&(peek(request + 8, 1).unwrap_or(0) as u8)))
            }
        }
    };
    if on_foot && prepared_ready(&opts) && SPAWN_PENDING.swap(false, Relaxed) {
        let base = BASE.load(Relaxed);
        let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
        tracing::info!(thread = crate::title_settings::thread_id(), "title cheats: the game's ped spawn ran; making the test ped inside it");
        // (A panic must not unwind into the game's code.)
        let done = std::panic::catch_unwind(|| {
            if player == 0 {
                Err("No player in the world yet.".to_owned())
            } else if opts.old {
                spawn_test_ped(base, player)
            } else {
                swap_spawn(base, player, saved)
            }
        })
        .unwrap_or_else(|_| Err("a panic in our code".to_owned()));
        match done {
            Ok(text) => {
                tracing::info!(what = %text, "title cheats: made by the game");
                feed::cheat_outcome(Cheat::SpawnTestPed, Outcome::Applied, text);
            }
            Err(why) => {
                tracing::info!(why = %why, "title cheats: not made");
                feed::cheat_outcome(Cheat::SpawnTestPed, Outcome::Refused, why);
            }
        }
    }
    INSIDE.with(|i| i.set(false));
}
/// What the swapped spawn changes, read from `%LOCALAPPDATA%\revictory\mpspawn.txt` at every
/// SPAWN press (lines `key=value`; `VICTORY_MP_SWAP`, `VICTORY_MP_PED_MODEL`,
/// `VICTORY_MP_SPAWN_FULL` still count when the file does not say). So the variations of the
/// test are made by editing a text file while the game runs, not by restarting it.
///
/// ```text
/// mode=full     what is changed: pos (only where it stands), model (and the model), full (and
///               the variation descriptor; the default)
/// foot=1        wait for a ped made on foot (0: the next one, a driver too)
/// flags=keep    keep the game's own flag bits of the model index (drop: the plain index)
/// ahead=4       metres in front of the player
/// model=0       0 the player's own character, 1 the other one
/// old=0         1: the old way (the complete spawn called from outside)
/// index=4654    the model index (4654, the story character that is drawn, the default; 0: the
///               player's own, which is kept but not drawn)
/// desc=         its 12-byte variation descriptor, comma separated (empty: prepared here)
/// face=0        puppets face the remote player's heading (rows written; jittery for now)
/// putflag=1     the placement's second flag (0: it also resets the ped's movement, maybe)
/// goto=66d9ae0  the movement task class copied for following (vtable rva, hex)
/// goto_at=210;2c0  its target's offsets; goto_mbr=25c its speed's offset (0: none)
/// follow=1      puppets walk to the remote player (the game's go-to movement task)
/// snap=6        ...and are put there when farther than this (metres)
/// task=none,0,3;none,0,5;none,2,0;none,1,1  what (several, separated by ;) the puppet's AI is given: none|clone,TREE,PRIO[,VTABLE-RVA]
/// walk_task=none,0,3;clone,0,5,6519000  ...instead while its player moves (the game's wandering: its walk)
/// walk_from=0.6  the speed (m/s) a stand-in starts walking at (stands again below half of it)
/// camera_lag=1  drawn frames the name tags' camera is behind the camera read as they are drawn
/// orphan=1      take the ped out of the ambient population's table (no wander, no removal)
/// types=        the spawn types swapped (byte 8; 29 stands, 26 walks; empty: any on foot)
/// req=8:22,9:0  bytes written into the spawn request last (offset:value)
/// story=1       puppets are story characters from a swapped spawn (0: a pedestrian taken)
/// plain=1       the request made like the player's creation's (kind 1, +0x94 bit 0 clear)
/// vflag=1       the variation request's last argument (1: as the player's creation)
/// reqcopy=ours  the request's own copies of model and descriptor: ours | none | game
/// wait=5        seconds from the press (the assets asked for) to the spawn that uses them
/// side=0        metres to the player's right of that place (negative: left)
/// pop=1         the population type it is made with (1: as the player and the story characters;
///               the crowd's 5 is removed by the game at will; 0: as the game asked)
/// place=after   request (in the spawn's request) | after (moved once it exists) | none
/// marker=0      1: the drawn figure over a test ped (0: only the real ped, if it is drawn)
/// ```
#[derive(Clone, Debug, PartialEq)]
struct SwapOptions {
    mode: String,
    foot: bool,
    keep_flags: bool,
    ahead: f32,
    model: usize,
    old: bool,
    marker: bool,
    /// Where the ped is put: `request` (in the game's spawn request: the game removed such a ped
    /// within 3 s, 2026-12-02), `after` (the game's spawn runs as it would, and the ped is moved
    /// with the game's own placement once it exists, as the pull cheat does), `none` (left).
    place: String,
    /// The population type the ped is made with (the request's first word, which the spawn
    /// copies to the ped's `+0xc0` and `+0xc2`): the game's crowd spawns ask 5 and removes such
    /// peds when it likes (a swapped one went within a second, 2026-12-03); the player and the
    /// story characters are made with 1. 0: as the game asked.
    pop: u16,
    /// Metres to the player's right of the place ahead (negative: left), so that the ped does
    /// not stand straight behind the player's head as the camera sees it.
    side: f32,
    /// Seconds between the SPAWN press, when the model's variation assets are requested, and the
    /// spawn that uses them (a ped made in the same instant as the request had no body drawn,
    /// 2026-12-03: the assets were not loaded yet).
    wait: f32,
    /// A model index to use instead of the player's (0: the player's), and its variation
    /// descriptor as 12 bytes (empty: prepared as the player creation does). For telling whether
    /// a swapped ped goes undrawn because of the protagonist's model or because of the swap.
    index: u32,
    desc: Vec<u8>,
    /// What the swap writes into the game's request's own copies of the model (`+0xc`) and the
    /// descriptor (`+0x54`), which the spawn's setup reads besides its arguments: `ours` (the
    /// swapped ones, the default), `none` (left empty, as the player's creation leaves them),
    /// `game` (left as the game set them: the crowd ped's).
    reqcopy: String,
    /// The last argument of the variation request: 1 as the player's creation passes, or the
    /// request kind the game's other creations pass (the request's byte 8).
    vflag: u8,
    /// Make the request like the player's creation's: its kind byte (`+0x8`) 1 and bit 0 of
    /// `+0x94` clear. With that bit set (every crowd request has it) the spawn leaves out its
    /// call of `+0x2a6520`, which the player's creation does not.
    plain: bool,
    /// Puppets face the remote player's heading (their rows written after each placement).
    face: bool,
    /// The placement's second flag (1 as the player creation passes; 0 also calls `+0x52ae3f0`).
    putflag: u8,
    /// Puppets are story characters made by a swapped spawn (0: the nearest pedestrian taken).
    story: bool,
    /// Bytes written into the game's spawn request last (`req=8:22,9:0`: offset:value, hex or
    /// decimal offsets below 0x168), for trying what the request's fields do without a build.
    req: Vec<(usize, u8)>,
    /// The spawns swapped: their ped type (the request's byte 8). The spawn census of
    /// 2026-12-03 (`spawn_census`): type 29 peds stood where they were made (8 of 8, 0 m in 10 s:
    /// a scenario, a phone or a smoke), type 26 walked off 30 to 70 m, type 9 drove. Empty: any.
    types: Vec<u8>,
    /// Take the made ped out of the ambient population's table (`orphan=1`), so that the
    /// population does not manage it (wander, remove).
    orphan: bool,
    /// What the puppet's AI is given once it is ours (`task=MODE,TREE,PRIO[,VT]`): `none` clears
    /// the tree's slot at that priority, `clone` gives it a copy of a task of class VT (a vtable
    /// rva, hex) taken from a ped near the player. Empty: nothing.
    task: String,
    /// The same for a stand-in sitting in a vehicle, given again every second: the game gives a
    /// ped it seats its default (ambient) task back, and a driver's drives the car off (it spins
    /// its wheels against the placement). `none,0,5`: that default cleared.
    seat_task: String,
    /// How long a stand-in brought beside a vehicle waits there before it is seated (ms).
    seat_wait_ms: u64,
    /// What a stand-in on foot is given while its player moves (faster than `walk_from` m/s;
    /// `task=` again below half that): the game's wandering, which plays the game's own walk
    /// while the stand-in is put where its player is (2026-12-04). Empty: `task=` always.
    walk_task: String,
    walk_from: f32,
    /// How many drawn frames behind the camera read when drawn the name tags' camera is: the
    /// picture they go over was made from an earlier one (the tags ran ahead of the people
    /// when the camera turned, 2026-12-04).
    camera_lag: usize,
    /// Puppets walk to the remote player with the game's go-to movement task (`follow=1`),
    /// put there only when more than `snap` metres away; 0: put there every tick.
    follow: bool,
    snap: f32,
    /// The movement task class copied for following (a vtable rva), where its target is (its
    /// offsets, `;`-separated) and where its speed is (0: not written).
    seat_driver: u32,
    /// Where a remote driver's character comes from: `seat` (default: any stand-in, put in the
    /// driver's seat of the car made for them) or `traffic` (a driver of the game's traffic,
    /// already sitting in its car, which becomes theirs).
    driver_from: String,
    /// A debugging aid: the player put here (once per change of the value).
    tp_player: Option<[f32; 3]>,
    seat_passenger: u32,
    goto_vt: usize,
    goto_at: Vec<usize>,
    goto_mbr: usize,
    /// The tree and priority the go-to task is given at (`goto_tree=`, `goto_prio=`).
    goto_tree: usize,
    goto_prio: u32,
    /// A setter the task's target is given through (`goto_set=` rva: `fn(task, &[x, y, z, 0])`,
    /// e.g. `+0x11e7630` for `+0x66d9ae0`, as the game's task builder `+0x11e6680` calls it);
    /// called once when the task is made and when the target moves more than a metre.
    goto_set: usize,
    /// Writes into the puppet's components every tick while the remote player moves
    /// (`move_poke=TYPE:OFF:KIND:VALUE;...`, hex type and offset; KIND f (f32), b (u8), i (u32))
    /// and while it stands (`idle_poke=`): for finding what the motion reads.
    move_poke: Vec<(usize, usize, char, f64)>,
    idle_poke: Vec<(usize, usize, char, f64)>,
}

impl SwapOptions {
    fn parse(text: &str) -> Self {
        let env = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_owned());
        let mut o = Self {
            mode: env("VICTORY_MP_SWAP").unwrap_or_else(|| "full".to_owned()),
            foot: true,
            keep_flags: true,
            ahead: TEST_PED_AHEAD,
            model: env("VICTORY_MP_PED_MODEL").and_then(|v| v.parse().ok()).filter(|w| *w <= 1).unwrap_or(0),
            old: env("VICTORY_MP_SPAWN_FULL").is_some_and(|v| v == "1"),
            marker: false,
            place: "after".to_owned(),
            pop: 1,
            side: 0.0,
            wait: 5.0,
            // The story character the game itself makes at the start of play (2026-12-03: the
            // only model that, swapped in, the game both keeps and draws: a real character in
            // the player's clothes; the player's own 4652 is kept but never drawn, 4653 and the
            // crowd's models are removed within seconds).
            index: STORY_MODEL,
            desc: Vec::new(),
            reqcopy: "ours".to_owned(),
            vflag: 1,
            plain: true,
            // Writing the rows fights the ped's own turning (a blur of two facings, 2026-12-03);
            // off until its own heading is set the game's way.
            face: false,
            putflag: std::env::var("VICTORY_MP_PUT_FLAG").ok().and_then(|v| v.trim().parse().ok()).filter(|f| *f <= 1).unwrap_or(1),
            story: true,
            req: Vec::new(),
            // Any walker (2026-12-03: type 29 scenario peds are rare and their scenario pulls
            // them back to its spot; with their tasks cleared, walkers stand as well).
            types: Vec::new(),
            orphan: true,
            // The ambient behaviour (primary tree, default priority), the movement (movement
            // tree) and the secondary task cleared: the ped stands idle where it is put
            // (2026-12-03, seen standing for 30 s; with any of them left it walks in place).
            // (Priority 3 as well: a stand-in may come with a task there that has the game give
            // its wandering back each tick, 2026-12-04.)
            task: "none,0,3;none,0,5;none,2,0;none,1,1".to_owned(),
            seat_task: "none,0,5".to_owned(),
            seat_wait_ms: 3000,
            walk_task: "none,0,3;clone,0,5,6519000".to_owned(),
            walk_from: 0.6,
            camera_lag: 1,
            // Off until an on-foot go-to class is known (2026-12-03: +0x66beff0 is a vehicle's:
            // it read the vehicle components of the ped it was given to and crashed the game).
            follow: false,
            snap: 6.0,
            seat_driver: 0,
            tp_player: None,
            seat_passenger: 1,
            driver_from: "seat".to_owned(),
            goto_vt: 0,
            goto_at: vec![0x210],
            goto_mbr: 0,
            goto_tree: 2,
            goto_prio: 0,
            goto_set: 0,
            move_poke: Vec::new(),
            idle_poke: Vec::new(),
        };
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("");
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "mode" if matches!(v, "pos" | "model" | "full") => o.mode = v.to_owned(),
                "foot" => o.foot = v != "0",
                "flags" => o.keep_flags = v != "drop",
                "ahead" => o.ahead = v.parse().ok().filter(|a: &f32| (0.5..=50.0).contains(a)).unwrap_or(o.ahead),
                "model" => o.model = v.parse().ok().filter(|w| *w <= 1).unwrap_or(o.model),
                "old" => o.old = v == "1",
                "marker" => o.marker = v == "1",
                "place" if matches!(v, "request" | "after" | "none") => o.place = v.to_owned(),
                "index" => o.index = v.parse().ok().filter(|i: &u32| *i < NO_MODEL).unwrap_or(o.index),
                "desc" => {
                    let b: Vec<u8> = v.split(|c: char| c == ',' || c.is_whitespace()).filter(|x| !x.is_empty()).filter_map(|x| x.parse().ok()).collect();
                    if b.len() == 12 {
                        o.desc = b;
                    }
                }
                "plain" => o.plain = v != "0",
                "face" => o.face = v != "0",
                "putflag" => o.putflag = v.parse().ok().filter(|f| *f <= 1).unwrap_or(o.putflag),
                "story" => o.story = v != "0",
                "orphan" => o.orphan = v != "0",
                "task" => o.task = v.to_owned(),
                "seat_wait_ms" => o.seat_wait_ms = v.parse().unwrap_or(o.seat_wait_ms),
                "seat_task" => o.seat_task = v.to_owned(),
                "walk_task" => o.walk_task = v.to_owned(),
                "camera_lag" => o.camera_lag = v.parse().ok().filter(|n: &usize| *n <= 8).unwrap_or(o.camera_lag),
                "walk_from" => o.walk_from = v.parse().ok().filter(|s: &f32| (0.05..=20.0).contains(s)).unwrap_or(o.walk_from),
                "follow" => o.follow = v != "0",
                "tp_player" => {
                    let v: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    o.tp_player = (v.len() == 3).then(|| [v[0], v[1], v[2]]);
                }
                "driver_from" => o.driver_from = v.to_owned(),
                "seat_driver" => o.seat_driver = v.parse::<i64>().map(|n| n as u32).unwrap_or(o.seat_driver),
                "seat_passenger" => o.seat_passenger = v.parse::<i64>().map(|n| n as u32).unwrap_or(o.seat_passenger),
                "goto" => o.goto_vt = usize::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0),
                "goto_at" => o.goto_at = v.split(';').filter_map(|x| usize::from_str_radix(x.trim().trim_start_matches("0x"), 16).ok()).filter(|x| *x < 0x400).collect(),
                "goto_set" => o.goto_set = usize::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0),
                "goto_tree" => o.goto_tree = v.parse().ok().filter(|t: &usize| *t <= 3).unwrap_or(o.goto_tree),
                "goto_prio" => o.goto_prio = v.parse().ok().filter(|p: &u32| *p <= 6).unwrap_or(o.goto_prio),
                "move_poke" => o.move_poke = parse_pokes(v),
                "idle_poke" => o.idle_poke = parse_pokes(v),
                "goto_mbr" => o.goto_mbr = usize::from_str_radix(v.trim_start_matches("0x"), 16).unwrap_or(0).min(0x3fc),
                "snap" => o.snap = v.parse().ok().filter(|s: &f32| (0.5..=100.0).contains(s)).unwrap_or(o.snap),
                "types" => o.types = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
                "req" => {
                    o.req = v
                        .split(',')
                        .filter_map(|pair| {
                            let (a, b) = pair.trim().split_once(':')?;
                            let a = a.trim();
                            let off = if let Some(h) = a.strip_prefix("0x") { usize::from_str_radix(h, 16).ok()? } else { a.parse().ok()? };
                            (off < 0x168).then_some((off, b.trim().parse().ok()?))
                        })
                        .collect();
                }
                "vflag" => o.vflag = v.parse().unwrap_or(o.vflag),
                "reqcopy" if matches!(v, "ours" | "none" | "game") => o.reqcopy = v.to_owned(),
                "wait" => o.wait = v.parse().ok().filter(|w: &f32| (0.0..=120.0).contains(w)).unwrap_or(o.wait),
                "side" => o.side = v.parse().ok().filter(|s: &f32| s.abs() <= 20.0).unwrap_or(o.side),
                "pop" => o.pop = v.parse().ok().filter(|p: &u16| *p <= 15).unwrap_or(o.pop),
                _ => {}
            }
        }
        o
    }

    /// Whether the cartoon marker is drawn over the test peds (looked at once a second).
    fn marker_on() -> bool {
        Self::live().marker
    }

    /// The options as the file says them, read at most once a second (for what runs often).
    fn live() -> Self {
        static CACHE: std::sync::Mutex<Option<(std::time::Instant, SwapOptions)>> = std::sync::Mutex::new(None);
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, o)) = &*cache
            && at.elapsed() < Duration::from_secs(1)
        {
            return o.clone();
        }
        let o = Self::load();
        *cache = Some((std::time::Instant::now(), o.clone()));
        o
    }

    fn load() -> Self {
        let text = std::env::var_os("LOCALAPPDATA")
            .map(|d| std::path::PathBuf::from(d).join("revictory").join("mpspawn.txt"))
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        Self::parse(&text)
    }
}

/// The player's own model: its hash from the game's configuration (`VICTORY_MP_PED_MODEL=1`: the
/// other main character's), and its index in the model registry.
fn own_model(base: usize, which: usize) -> Result<(u64, u32), String> {
    let hash = (|| {
        let root = peek(base + CONFIG_ROOT, 8)? as usize;
        let list = peek(root + 0x20, 8)? as usize;
        // 1 is the other main character (the second hash, 0x10 on); the default 0 is the
        // player's own, whose model is certainly loaded.
        peek(list + 0x390 + 0x10 * which, 8)
    })()
    .filter(|h| *h != 0)
    .ok_or("the player's model hash cannot be found in the game's configuration")?;
    type Lookup = unsafe extern "system" fn(u64, *mut u32, u8) -> usize;
    let mut index = NO_MODEL;
    // SAFETY: the model registry's lookup (compared at load), as the player creation
    // calls it; it writes the index into ours.
    unsafe { game::<Lookup>(base, MODEL_LOOKUP)(hash, &mut index, 0) };
    if index & NO_MODEL == NO_MODEL {
        return Err(format!("The game has no model for the player's hash {hash:#018x}; not made."));
    }
    Ok((hash, index))
}

/// The model's variation descriptor (12 bytes), prepared as the game's player creation does it
/// before its spawn: `+0x5b56080(&desc, index, 0)`; then `+0x5b56120(index, 0)` gives the model's
/// first variation record (null: none), and with it `+0x75e940(&desc, index, record[0])` makes
/// the descriptor proper; then `+0x5bafa20(&buf, index, &desc, 1)`.
fn prepare_descriptor(base: usize, model: u32) -> Descriptor {
    let mut desc = Descriptor([0u8; 32]);
    type Prep = unsafe extern "system" fn(*mut Descriptor, u32, u32);
    type Record = unsafe extern "system" fn(u32, u32) -> *const u32;
    type Request = unsafe extern "system" fn(*mut u8, u32, *const Descriptor, u8);
    // SAFETY: the game's four preparation functions (compared at load), called with the
    // arguments its player creation passes, in its order, on buffers larger than what it
    // gives them; on the game's own spawn call-in.
    unsafe {
        game::<Prep>(base, VARIATION_DESC)(&mut desc, model, 0);
        let record = game::<Record>(base, VARIATION_LOOKUP)(model, 0);
        if !record.is_null() {
            let mut proper = Descriptor([0u8; 32]);
            game::<Prep>(base, VARIATION_KEY)(&mut proper, model, record.read_unaligned());
            desc.0[..12].copy_from_slice(&proper.0[..12]);
        }
        // The request the game's player creation holds through the spawn and releases after: the
        // game may keep this buffer's address (it is the handle of the model's variation
        // assets), so it is not a local that is gone when this returns (2026-12-02: the swapped
        // ped's body was not drawn, only a prop; a dangling handle is one reason it might not).
        let more = request_buffer(base);
        game::<Request>(base, VARIATION_REQUEST)(more, model, &desc, SwapOptions::load().vflag);
    }
    tracing::info!(descriptor = ?&desc.0[..12], "title cheats: the model's variation descriptor, prepared as the game's player creation does");
    desc
}

#[repr(C, align(16))]
struct Descriptor([u8; 32]);

/// The game's answer to "are this variation's assets in" (`VARIATION_READY`).
fn variation_ready(base: usize, index: u32, desc: &Descriptor) -> bool {
    type Ready = unsafe extern "system" fn(u32, *const Descriptor, u32) -> u8;
    // SAFETY: the game's own query (compared at load), as its ped creation asks it.
    unsafe { game::<Ready>(base, VARIATION_READY)(index & NO_MODEL, desc, 0) & 1 != 0 }
}

/// The variation requests made and not yet released (their buffers, leaked: the game may keep
/// their addresses while they are live).
static REQUESTS: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
/// The swapped spawn has used its request: the next spawn call releases it.
static RELEASE_PENDING: AtomicBool = AtomicBool::new(false);

/// A buffer for a new variation request, the ones before it released first (a request is asked
/// again when its variation did not come, and one asked for an earlier press is not needed).
fn request_buffer(base: usize) -> *mut u8 {
    release_requests(base);
    let more: &'static mut [u64; 8] = Box::leak(Box::new([0u64; 8]));
    let at = more.as_mut_ptr().cast::<u8>();
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner()).push(at as usize);
    at
}

/// Releases every live variation request, as the player's creation does after its spawn.
fn release_requests(base: usize) {
    let old: Vec<usize> = std::mem::take(&mut *REQUESTS.lock().unwrap_or_else(|e| e.into_inner()));
    type Release = unsafe extern "system" fn(*mut u8);
    for r in &old {
        // SAFETY: a request the game's `+0x5bafa20` filled in, released once (taken from the list).
        unsafe { game::<Release>(base, VARIATION_RELEASE)(*r as *mut u8) };
    }
    if !old.is_empty() {
        tracing::info!(count = old.len(), "title cheats: variation requests released");
    }
}

fn parse_pokes(v: &str) -> Vec<(usize, usize, char, f64)> {
    v.split(';')
        .filter_map(|p| {
            let mut it = p.trim().split(':');
            let ty = usize::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?;
            let off = usize::from_str_radix(it.next()?.trim_start_matches("0x"), 16).ok()?;
            let kind = it.next()?.chars().next()?;
            let val: f64 = it.next()?.parse().ok()?;
            (ty < 0x1f8 && off < 0x2000 && matches!(kind, 'f' | 'b' | 'i')).then_some((ty, off, kind, val))
        })
        .collect()
}

/// Writes `pokes` into `ped`'s components (`move_poke=`, `idle_poke=`); `{speed}` style values are
/// not supported: a value of -1 for an `f` write means the remote player's speed.
fn poke_ped(base: usize, ped: usize, pokes: &[(usize, usize, char, f64)], speed: f32, heading: f32) {
    let (hs, hc) = heading.sin_cos();
    let Some(id) = peek(ped + ENTITY_ID, 4).map(|v| v as u32) else { return };
    for &(ty, off, kind, val) in pokes {
        let Some(c) = component(base, id, ty) else { continue };
        let at = c + off;
        // SAFETY: a component of a live ped of the game's (found through its entity tables),
        // written as the setting says, on the game's update (a debugging aid).
        unsafe {
            match kind {
                // -1: the speed; -2 and -3: the velocity's x and y (speed along the heading).
                'f' => (at as *mut f32).write_volatile(if val == -1.0 {
                    speed
                } else if val == -2.0 {
                    speed * hc
                } else if val == -3.0 {
                    speed * hs
                } else {
                    val as f32
                }),
                'b' => (at as *mut u8).write_volatile(val as u8),
                _ => (at as *mut u32).write_volatile(val as u32),
            }
        }
    }
}

/// The game's answer to "is this model loaded" (`MODEL_LOADED`).
fn model_loaded(base: usize, index: u32) -> bool {
    type Loaded = unsafe extern "system" fn(u32) -> u8;
    // SAFETY: the game's own query (compared at load), as its ped creation asks it.
    unsafe { game::<Loaded>(base, MODEL_LOADED)(index & NO_MODEL) & 1 != 0 }
}

/// The descriptor `desc=` gives (its assets still asked for with it), else one prepared here.
fn descriptor_for(base: usize, index: u32, opts: &SwapOptions) -> Descriptor {
    if opts.desc.len() != 12 {
        return prepare_descriptor(base, index);
    }
    let mut d = Descriptor([0u8; 32]);
    d.0[..12].copy_from_slice(&opts.desc);
    type Request = unsafe extern "system" fn(*mut u8, u32, *const Descriptor, u8);
    let more = request_buffer(base);
    // SAFETY: as in `prepare_descriptor`: the game's variation request, compared at load.
    unsafe { game::<Request>(base, VARIATION_REQUEST)(more, index & NO_MODEL, &d, opts.vflag) };
    tracing::info!(index = index & NO_MODEL, descriptor = ?&d.0[..12], "title cheats: the descriptor given in mpspawn.txt");
    d
}

/// Where the swapped spawn put its ped (and when asked): the mod looks for the ped there once the
/// game's spawn has returned, and keeps it in [`TEST_PED_LIST`].
/// The swapped ped is moved next to the player once it is found (`place=after`).
static SWAP_MOVE_AFTER: AtomicBool = AtomicBool::new(false);

static SWAP_TARGET: std::sync::Mutex<Option<([f32; 3], std::time::Instant)>> = std::sync::Mutex::new(None);

/// The swapped ped under watch: its address, its entity id, when it began, when it was last logged.
static WATCH: std::sync::Mutex<Option<(usize, u32, std::time::Instant, Option<std::time::Instant>)>> = std::sync::Mutex::new(None);

/// For 45 s after a swapped spawn, once a second: the ped's state (is it still the same entity,
/// where, how far from the player, the words that differ between a drawn ped and one that is
/// not) and the peds near the player, to read afterwards from the log what became of it.
fn watch_swapped() {
    let mut watch = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    let Some((ped, id, began, last)) = *watch else { return };
    if began.elapsed() > Duration::from_secs(45) {
        *watch = None;
        return;
    }
    if last.is_some_and(|l| l.elapsed() < Duration::from_secs(1)) {
        return;
    }
    *watch = Some((ped, id, began, Some(std::time::Instant::now())));
    let base = BASE.load(Relaxed);
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    let same = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32 == id && player != 0 && peek(ped, 8) == peek(player, 8);
    let me = player_world(player).map(|p| p.0);
    let there = if same { player_world(ped).map(|p| p.0) } else { None };
    let dist = me.zip(there).map(|(a, b)| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt());
    let w = |off: usize| format!("{:#x}", peek(ped + off, 8).unwrap_or(0));
    tracing::info!(
        secs = began.elapsed().as_secs(),
        same,
        ?there,
        ?dist,
        w18 = %w(0x18),
        w28 = %w(0x28),
        w30 = %w(0x30),
        we8 = %w(0xe8),
        wf0 = %w(0xf0),
        wf8 = %w(0xf8),
        primary = %task_tree(base, ped, 0).map_or(String::new(), |tr| (0..12).map(|i| format!("{:x}", peek(peek(tr + 0x20 + i * 8, 8).unwrap_or(0) as usize, 8).map_or(0, |v| (v as usize).wrapping_sub(base)) & 0xfff_ffff)).collect::<Vec<_>>().join(" ")),
        "title cheats: watching the swapped ped"
    );
    // Once, a few seconds on, what the game has made of the ped, to put beside the player's.
    if same && began.elapsed().as_secs() == 4 {
        dump_ped("swapped+4s", ped);
    }
    if let (Some(me), true) = (me, began.elapsed().as_secs() % 5 == 0) {
        census(base, player, me);
    }
}

/// The peds within 15 m of `pos`, one line: address, entity id, distance, its intelligence
/// object and the word at +0xf8.
fn census(base: usize, player: usize, pos: [f32; 3]) {
    let (Some(pool), class) = (peek(base + PED_POOL, 8).map(|p| p as usize), peek(player, 8)) else { return };
    let (Some(storage), Some(elem), Some(capacity)) = (peek(pool, 8).map(|v| v as usize), peek(pool + 8, 4).map(|v| v as usize), peek(pool + 0xc, 4).map(|v| v as usize)) else { return };
    if storage == 0 || elem == 0 || elem > 0x10000 || capacity > 100_000 {
        return;
    }
    let mut near = Vec::new();
    for i in 0..capacity {
        let p = storage + i * elem;
        if p == player || peek(p, 8) != class || peek(p + ENTITY_ID, 4).unwrap_or(0) == 0 {
            continue;
        }
        let Some((at, _)) = player_world(p) else { continue };
        let d = ((at[0] - pos[0]).powi(2) + (at[1] - pos[1]).powi(2) + (at[2] - pos[2]).powi(2)).sqrt();
        if d <= 15.0 {
            near.push(format!("{p:#x}/id{}/{d:.0}m/ai{}/f8{}", peek(p + ENTITY_ID, 4).unwrap_or(0), u8::from(peek(p + 0x28, 8).unwrap_or(0) != 0), u8::from(peek(p + 0xf8, 8).unwrap_or(0) > 0xffff)));
        }
    }
    tracing::info!(count = near.len(), peds = %near.join(" "), "title cheats: peds within 15 m");
}

/// Whether the mod draws its cartoon figure over the test peds (`marker=1` in `mpspawn.txt`).
pub(crate) fn test_markers_on() -> bool {
    SwapOptions::marker_on()
}

/// Called every so often by the mod: finds the ped the swapped spawn made (a ped of the player's
/// class near the target) and keeps its address. Gives up after 15 s.
pub(crate) fn find_swapped() {
    watch_swapped();
    let mut target = SWAP_TARGET.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, since)) = *target else { return };
    if since.elapsed() > Duration::from_secs(15) {
        *target = None;
        tracing::info!("title cheats: the swapped spawn's ped was not found near the target within 15 s");
        return;
    }
    let base = BASE.load(Relaxed);
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    if player == 0 {
        return;
    }
    if let Some((ped, d)) = nearest_pedestrian(base, player, at, 3.0, &test_peds()) {
        keep_test_ped(ped);
        *target = None;
        let id = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32;
        *WATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some((ped, id, std::time::Instant::now(), None));
        tracing::info!(ped = format_args!("{ped:#x}"), metres = d, "title cheats: the swapped spawn's ped found");
        orphan_ped(base, ped);
        dump_ped("swapped", ped);
        dump_ped("player", player);
        // Made for a remote player's puppet: it is that puppet's now.
        let for_player = SWAP_FOR.swap(-1, Relaxed);
        if SWAP_WANT_DRIVER.swap(false, Relaxed) {
            SWAPPED_AS_DRIVER.store(ped, Relaxed);
        }
        if for_player >= 0 {
            let mut puppets = PUPPETS.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = puppets.iter_mut().find(|p| i32::from(p.player) == for_player) {
                p.ped = ped;
                p.ped_id = id;
                p.seated_in = 0;
                tracing::info!(player = for_player, ped = format_args!("{ped:#x}"), id, "title cheats: a story character stands for a remote player");
                orphan_ped(base, ped);
            }
            return;
        }
        let opts = SwapOptions::load();
        if SWAP_MOVE_AFTER.load(Relaxed)
            && let Some(to) = place_by(player, opts.ahead, opts.side)
        {
            // The pull cheat's own keeping: the game's update puts it there with the game's
            // placement, now and every so often, while it is still the same entity.
            *PULL_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(to);
            PULL_ID.store(id_of(ped), Relaxed);
            PULL_LAST.store(0, Relaxed);
            PULL_PED.store(ped, Relaxed);
            set_ticking(true);
            tracing::info!(ped = format_args!("{ped:#x}"), x = to[0], y = to[1], z = to[2], "title cheats: the swapped ped is kept next to the player (the pull's placement)");
        }
    }
}

fn id_of(ped: usize) -> u64 {
    peek(ped + ENTITY_ID, 4).unwrap_or(0)
}

/// The game's own next ped spawn, changed on its way in (`VICTORY_MP_SPAWN_FULL=1`: the old way,
/// the complete spawn called from here, whose ped was made but not drawn): the model becomes the
/// player's, its variation descriptor ours, and the position row of the game's own request the
/// place 4 m ahead of the player. The rest (the game's own setup, its lists, its drawing) is
/// the game's ordinary path, which a ped made from outside it lacked.
fn swap_spawn(base: usize, player: usize, saved: *mut usize) -> Result<String, String> {
    if TEST_PEDS.load(Relaxed) as u32 >= TEST_PEDS_MAX {
        return Err(format!("Already made {TEST_PEDS_MAX} test peds this run (each takes a slot; restart the game for more)."));
    }
    if saved.is_null() {
        return Err("the hook gave no registers to change".to_owned());
    }
    let (pos, fwd) = player_world(player).ok_or("the player's position cannot be read")?;
    let opts = SwapOptions::load();
    let (hash, index) = if opts.index != 0 { (0, opts.index) } else { own_model(base, opts.model)? };
    let len = (fwd[0] * fwd[0] + fwd[1] * fwd[1]).sqrt().max(1e-3);
    let at = [pos[0] + fwd[0] / len * opts.ahead, pos[1] + fwd[1] / len * opts.ahead, pos[2]];
    // How much of the spawn to change (`VICTORY_MP_SWAP`): "pos" only where the ped stands (the
    // game's own model, to tell a ped that is not drawn because of its model from one that is
    // not drawn at all), "model" also the model index (the game's own descriptor), anything
    // else (the default) the descriptor too.
    let how = opts.mode.clone();
    let mut spawned_at = at;
    // Lives for the rest of the run (at most three of them): the game may keep the pointer.
    // The descriptor asked for at the press (its assets have had `wait` seconds), else one now.
    let prepared = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|(i, _, _)| *i == index);
    let desc: &'static Descriptor = match prepared {
        // SAFETY: a descriptor leaked at the press, never freed.
        Some((_, at, since)) => {
            tracing::info!(waited_s = since.elapsed().as_secs_f32(), ready = variation_ready(base, index, unsafe { &*(at as *const Descriptor) }), "title cheats: the swap uses the descriptor asked for at the press");
            unsafe { &*(at as *const Descriptor) }
        }
        None => Box::leak(Box::new(descriptor_for(base, index, &opts))),
    };
    // SAFETY: the stub's saved registers, r9 r8 rdx rcx in memory order: r9 is the request the
    // game built for this spawn (the layout the player builder and the spawn share: the
    // transform rows at +0x10, which `+0xb4a300` copies into the ped), rdx its variation
    // descriptor, rcx the model index. What is written here is what the spawn runs with.
    unsafe {
        let request = saved.read() as *mut u8;
        if request.is_null() {
            return Err("the game's spawn had no request".to_owned());
        }
        let (fx, fy) = (-fwd[0] / len, -fwd[1] / len);
        let rows: [f32; 16] = [fy, -fx, 0.0, 0.0, fx, fy, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at[0], at[1], at[2], 0.0];
        if opts.pop != 0 {
            request.cast::<u16>().write_unaligned(opts.pop);
        }
        if opts.place == "request" {
            std::ptr::copy_nonoverlapping(rows.as_ptr().cast::<u8>(), request.add(0x10), 64);
        } else {
            // The ped is made where the game means it, and looked for there.
            let f = |off: usize| request.add(off).cast::<f32>().read_unaligned();
            spawned_at = [f(0x40), f(0x44), f(0x48)];
        }
        let (games_model, games_desc) = (saved.add(3).read() as u32, saved.add(2).read() as *const u8);
        tracing::info!(
            games_model,
            games_descriptor = ?if games_desc.is_null() { None } else { Some(std::slice::from_raw_parts(games_desc, 12).to_vec()) },
            how = %how,
            "title cheats: the spawn as the game made it"
        );
        if how != "pos" {
            // The game's own high bits of the index stay (the model index is the low 22 bits;
            // what is above is flags the game's spawn reads).
            let kept = if opts.keep_flags { games_model & !NO_MODEL } else { 0 };
            saved.add(3).write(((index & NO_MODEL) | kept) as usize);
        }
        if how != "pos" && how != "model" {
            saved.add(2).write(std::ptr::from_ref(desc) as usize);
        }
        let (old_model, old_desc) = (request.add(0xc).cast::<u32>().read_unaligned(), std::slice::from_raw_parts(request.add(0x54), 12).to_vec());
        if how != "pos" {
            match opts.reqcopy.as_str() {
                "ours" => {
                    request.add(0xc).cast::<u32>().write_unaligned(saved.add(3).read() as u32);
                    std::ptr::copy_nonoverlapping(saved.add(2).read() as *const u8, request.add(0x54), 12);
                }
                "none" => {
                    request.add(0xc).cast::<u32>().write_unaligned(NO_MODEL);
                    std::ptr::write_bytes(request.add(0x54), 0, 12);
                    // As the game's request initialiser leaves it (`+0x51e87f0`).
                    request.add(0x5c).cast::<u32>().write_unaligned(0xff03_0000);
                }
                _ => {}
            }
        }
        let (old_kind, old_94) = (request.add(8).read(), request.add(0x94).read());
        if opts.plain {
            request.add(8).write(1);
            request.add(0x94).write(old_94 & !1);
        }
        for (off, v) in &opts.req {
            request.add(*off).write(*v);
        }
        tracing::info!(old_model = format_args!("{old_model:#x}"), ?old_desc, reqcopy = %opts.reqcopy, old_kind, old_94, plain = opts.plain, req = ?opts.req, "title cheats: the request's own copies of model and descriptor");
    }
    TEST_PEDS.fetch_add(1, Relaxed);
    *SWAP_TARGET.lock().unwrap_or_else(|e| e.into_inner()) = Some((spawned_at, std::time::Instant::now()));
    // The ped holds its own variation once made: the request goes at the next spawn call, as the
    // player's creation releases its own right after its spawn.
    RELEASE_PENDING.store(true, Relaxed);
    SWAP_MOVE_AFTER.store(opts.place == "after", Relaxed);
    tracing::info!(hash = format_args!("{hash:#018x}"), model_index = index & NO_MODEL, x = at[0], y = at[1], z = at[2], "title cheats: the game's own spawn changed to the player's model, 4 m ahead");
    Ok("The game's own next pedestrian was changed into your character and placed 4 m ahead of you: look there. (The marker shows where it should be.)".to_owned())
}

/// The test peds the game made this run (their addresses), for the mod to watch: does the ped
/// still exist, where is it. A ped the game removed leaves its slot (the vtable word changes).
static TEST_PED_LIST: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());

/// Keeps a test ped: its address and its entity id, which tells the ped from whatever the game
/// puts in the slot after it (a removed ped's slot is reused, and a marker following the slot
/// then follows a pigeon or a passer-by).
/// The game's entity tables (see `mp_code::ecs`): archetypes at `+0xabbf3b0`, 0x238 bytes each.
const ARCHETYPES: usize = 0xabb_f3b0;
/// The intelligence component's type: its task trees are at `+0x650` (primary), `+0x658`,
/// `+0x660` (movement) and `+0x668` (motion); a tree keeps a task per priority at `+0x20`
/// (priority 5 holds the ped's default task: the ambient behaviour of a pedestrian, the player's
/// control of the player) and sets one with its vtable's `+0x40` (`+0x1121d90`, as the game's
/// player creation gives the player its default task). A task's vtable `+0x20` clones it.
const INTELLIGENCE: usize = 0x34;

fn component(base: usize, id: u32, ty: usize) -> Option<usize> {
    let arch = base + ARCHETYPES + ((id >> 17) & 0x1f) as usize * 0x238;
    let columns = peek(arch + 0x14, 4)? as usize;
    let col = peek(arch + 0x40 + ty, 1)? as usize;
    if col == 0xff || col >= columns || columns == 0 {
        return None;
    }
    let table = peek(arch + 0x20, 8)? as usize;
    let storage = peek(arch + 0x30, 8)? as usize;
    let slot = peek(table + ((id & 0x1ffff) as usize * columns + col) * 2, 2)? as usize;
    if slot == 0xffff || table == 0 || storage == 0 {
        return None;
    }
    Some(peek(storage + col * 16, 8)? as usize + slot * peek(storage + col * 16 + 8, 8)? as usize)
}

fn task_tree(base: usize, ped: usize, tree: usize) -> Option<usize> {
    let id = peek(ped + ENTITY_ID, 4)? as u32;
    let intel = component(base, id, INTELLIGENCE)?;
    peek(intel + 0x650 + tree.min(3) * 8, 8).map(|t| t as usize).filter(|t| *t > 0x10000)
}

/// A task of the class whose vtable is at `vt_rva`, in the task trees of a ped near `ped`.
fn find_task(base: usize, ped: usize, vt_rva: usize) -> Option<usize> {
    let pool = peek(base + PED_POOL, 8)? as usize;
    let storage = peek(pool, 8)? as usize;
    let elem = peek(pool + 8, 4)? as usize;
    let cap = peek(pool + 0xc, 4)? as usize;
    let class = peek(ped, 8)?;
    for i in 0..cap.min(2000) {
        let p = storage + i * elem;
        if p == ped || peek(p, 8) != Some(class) {
            continue;
        }
        for tree in 0..4 {
            let Some(t) = task_tree(base, p, tree) else { continue };
            for k in (0x20..0xa0).step_by(8) {
                let task = peek(t + k, 8).unwrap_or(0) as usize;
                if task > 0x10000 && peek(task, 8).map(|v| v as usize) == Some(base + vt_rva) {
                    return Some(task);
                }
            }
        }
    }
    None
}

/// Gives `ped` each `;`-separated task spec of `all` (see [`SwapOptions::task`]).
fn give_tasks(base: usize, ped: usize, all: &str) -> bool {
    let mut done = true;
    for spec in all.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        done &= give_one_task(base, ped, spec);
    }
    done
}

/// Which ped (by entity id: a slot is reused by the next ped) got which `task=` (it is given
/// again when the setting changes).
static TASKED: std::sync::Mutex<Vec<(u32, String)>> = std::sync::Mutex::new(Vec::new());

/// Gives `ped` the `task=` setting once (again when it changes); on the game's update.
fn keep_tasked(base: usize, ped: usize) {
    keep_tasked_with(base, ped, &SwapOptions::live().task);
}

/// Gives `ped` the task spec `spec` (see [`SwapOptions::task`]) once, and again when the ped's
/// trees no longer hold it (the game gives a stand-in its wandering back now and then).
fn keep_tasked_with(base: usize, ped: usize, spec: &str) {
    let id = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32;
    {
        let list = TASKED.lock().unwrap_or_else(|e| e.into_inner());
        if list.iter().any(|(p, s)| *p == id && s == spec) && holds_tasks(base, ped, spec) {
            return;
        }
    }
    if give_tasks(base, ped, spec) {
        let spec = spec.to_owned();
        let mut list = TASKED.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|(p, _)| *p != id);
        list.push((id, spec));
        if list.len() > 64 {
            list.remove(0);
        }
    }
}

fn give_one_task(base: usize, ped: usize, spec: &str) -> bool {
    let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return true;
    }
    let (Ok(tree), Ok(prio)) = (parts[1].parse::<usize>(), parts[2].parse::<u32>()) else { return true };
    let Some(t) = task_tree(base, ped, tree) else {
        tracing::info!(ped = format_args!("{ped:#x}"), "title cheats: the puppet has no task tree");
        return false;
    };
    let task = match parts[0] {
        "none" => 0usize,
        "clone" => {
            let Some(vt) = parts.get(3).and_then(|v| usize::from_str_radix(v.trim_start_matches("0x"), 16).ok()) else { return true };
            let Some(src) = find_task(base, ped, vt) else {
                // (Asked again each tick until one is near: said once in 10 s.)
                static SAID_MS: AtomicU64 = AtomicU64::new(0);
                let now = millis_since_start();
                if now.saturating_sub(SAID_MS.load(Relaxed)) > 10_000 {
                    SAID_MS.store(now, Relaxed);
                    tracing::info!(vt = format_args!("+{vt:#x}"), "title cheats: no task of that class near the player to copy");
                }
                return false;
            };
            type Clone = unsafe extern "system" fn(usize) -> usize;
            // SAFETY: the task's own clone (its vtable's fifth function, `+0x49a9920` and its
            // kind: a fresh task of its class from the game's task pool), on the game's update.
            let f: Clone = unsafe { std::mem::transmute::<usize, Clone>(peek(peek(src, 8).unwrap_or(0) as usize + 0x20, 8).unwrap_or(0) as usize) };
            let c = unsafe { f(src) };
            if c == 0 {
                tracing::info!("title cheats: the task's clone gave nothing");
                return true;
            }
            c
        }
        _ => return true,
    };
    let before: Vec<String> = (0..6).map(|i| format!("{:#x}", peek(peek(t + 0x20 + i * 8, 8).unwrap_or(0) as usize, 8).map_or(0, |v| (v as usize).wrapping_sub(base)))).collect();
    type SetTask = unsafe extern "system" fn(usize, usize, u32);
    // SAFETY: the tree's own "set the task at this priority" (its vtable's +0x40, as the game's
    // player creation calls it), on the game's update.
    let set: SetTask = unsafe { std::mem::transmute::<usize, SetTask>(peek(peek(t, 8).unwrap_or(0) as usize + 0x40, 8).unwrap_or(0) as usize) };
    unsafe { set(t, task, prio) };
    let after: Vec<String> = (0..6).map(|i| format!("{:#x}", peek(peek(t + 0x20 + i * 8, 8).unwrap_or(0) as usize, 8).map_or(0, |v| (v as usize).wrapping_sub(base)))).collect();
    tracing::info!(ped = format_args!("{ped:#x}"), %spec, task = format_args!("{task:#x}"), before = %before.join(" "), after = %after.join(" "), "title cheats: the puppet's AI given a task");
    true
}


/// Keeps a go-to task in the puppet's movement tree aimed at `target`: it walks (or runs) there
/// with the game's own animation, and stands when it is there (the task ends; it is given again
/// when the target moves away).
fn follow(base: usize, ped: usize, target: [f32; 3], speed: f32, far: f32) {
    let opts = SwapOptions::live();
    if opts.goto_vt == 0 {
        return;
    }
    let Some(tree) = task_tree(base, ped, opts.goto_tree) else { return };
    let current = peek(tree + 0x20 + opts.goto_prio as usize * 8, 8).unwrap_or(0) as usize;
    let ours = current > 0x10000 && peek(current, 8).map(|v| v as usize) == Some(base + opts.goto_vt);
    if !ours {
        if far < 1.0 {
            return;
        }
        let Some(src) = find_task(base, ped, opts.goto_vt) else {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::info!("title cheats: no go-to task near the player to copy (yet)");
            }
            return;
        };
        type Clone = unsafe extern "system" fn(usize) -> usize;
        // SAFETY: as in `give_one_task`: the task's own clone, on the game's update.
        let f: Clone = unsafe { std::mem::transmute::<usize, Clone>(peek(peek(src, 8).unwrap_or(0) as usize + 0x20, 8).unwrap_or(0) as usize) };
        let task = unsafe { f(src) };
        if task == 0 {
            return;
        }
        aim(task, target, speed, &opts);
        type SetTask = unsafe extern "system" fn(usize, usize, u32);
        // SAFETY: as in `give_one_task`: the tree's own SetTask, on the game's update.
        let set: SetTask = unsafe { std::mem::transmute::<usize, SetTask>(peek(peek(tree, 8).unwrap_or(0) as usize + 0x40, 8).unwrap_or(0) as usize) };
        unsafe { set(tree, task, opts.goto_prio) };
        tracing::info!(ped = format_args!("{ped:#x}"), task = format_args!("{task:#x}"), far, "title cheats: the puppet walks to the remote player (a go-to task)");
        return;
    }
    aim(current, target, speed, &opts);
}

/// Whether the ped's task trees are as `spec` leaves them: each `none` slot empty, each
/// `clone` slot holding a task of that class.
fn holds_tasks(base: usize, ped: usize, spec: &str) -> bool {
    spec.split(';').map(str::trim).filter(|s| !s.is_empty()).all(|one| {
        let parts: Vec<&str> = one.split(',').map(str::trim).collect();
        let (Some(tree), Some(prio)) = (parts.get(1).and_then(|v| v.parse::<usize>().ok()), parts.get(2).and_then(|v| v.parse::<usize>().ok())) else { return true };
        let Some(t) = task_tree(base, ped, tree) else { return true };
        let task = peek(t + 0x20 + prio * 8, 8).unwrap_or(0) as usize;
        match parts[0] {
            "none" => task == 0,
            "clone" => {
                let vt = parts.get(3).and_then(|v| usize::from_str_radix(v.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
                task > 0x10000 && peek(task, 8) == Some((base + vt) as u64)
            }
            _ => true,
        }
    })
}

/// The go-to task's target and speed.
fn aim(task: usize, target: [f32; 3], speed: f32, opts: &SwapOptions) {
    if opts.goto_set != 0 {
        static LAST: std::sync::Mutex<Option<(usize, [f32; 3])>> = std::sync::Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let moved = last.is_none_or(|(t, at)| t != task || ((at[0] - target[0]).powi(2) + (at[1] - target[1]).powi(2)).sqrt() > 1.0);
        if moved {
            #[repr(C, align(16))]
            struct V([f32; 4]);
            let v = V([target[0], target[1], target[2], 0.0]);
            type Set = unsafe extern "system" fn(usize, *const V);
            // SAFETY: the setter named in the settings, called as the game's task builder calls
            // it (the task, a vector), on the game's update (a debugging aid).
            unsafe { std::mem::transmute::<usize, Set>(BASE.load(Relaxed) + opts.goto_set)(task, &v) };
            *last = Some((task, target));
        }
    }
    let mbr = if speed > 4.5 { 3.0 } else if speed > 2.5 { 2.0 } else { 1.0f32 };
    for &off in &opts.goto_at {
        for (i, v) in target.iter().enumerate() {
            // SAFETY: a live go-to task of the game's (its class checked by the caller).
            unsafe { ((task + off + i * 4) as *mut f32).write_volatile(*v) };
        }
    }
    if opts.goto_mbr != 0 {
        // SAFETY: as above.
        unsafe { ((task + opts.goto_mbr) as *mut f32).write_volatile(mbr) };
    }
}

/// The ambient population's table of the peds it made (`[+0x99aad30]`, entries of 0x18 bytes at
/// `+0x440`: state byte, ped id at `+4`, request at `+8`, kind at `+0x10`), filled by
/// `+0xa7e7e0` right after each ambient spawn (state 1; 4 is a free entry). The population
/// manages the peds of this table: they wander, and are removed when it sees fit. A ped whose
/// entry is freed is no longer its own.
const POPULATION: usize = 0x99a_ad30;
const POPULATION_ENTRIES: usize = 0x440;
const POPULATION_MAX: usize = 557;

fn orphan_ped(base: usize, ped: usize) {
    if !SwapOptions::live().orphan {
        return;
    }
    let id = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32;
    let Some(mgr) = peek(base + POPULATION, 8).map(|m| m as usize).filter(|m| *m > 0x10000) else { return };
    for i in 0..POPULATION_MAX {
        let e = mgr + POPULATION_ENTRIES + i * 0x18;
        if peek(e + 4, 4).unwrap_or(0) as u32 == id && id != 0 {
            let (state, kind) = (peek(e, 1).unwrap_or(0), peek(e + 0x10, 2).unwrap_or(0));
            // SAFETY: the game's population table (its entry for this ped), the state byte as
            // `+0x535bad0` finds a free entry.
            unsafe { (e as *mut u8).write_volatile(4) };
            tracing::info!(ped = format_args!("{ped:#x}"), id, entry = i, state, kind, "title cheats: the ped taken out of the ambient population's table");
            return;
        }
    }
    let mut states = std::collections::BTreeMap::<u64, u32>::new();
    let mut sample = Vec::new();
    for i in 0..POPULATION_MAX {
        let e = mgr + POPULATION_ENTRIES + i * 0x18;
        *states.entry(peek(e, 1).unwrap_or(0xff)).or_default() += 1;
        if sample.len() < 8 && peek(e, 1).unwrap_or(4) != 4 {
            sample.push(format!("{i}:{:#x}", peek(e + 4, 4).unwrap_or(0)));
        }
    }
    tracing::info!(ped = format_args!("{ped:#x}"), id = format_args!("{id:#x}"), mgr = format_args!("{mgr:#x}"), ?states, sample = %sample.join(" "), "title cheats: the ped is not in the ambient population's table");
}

fn keep_test_ped(ped: usize) {
    let id = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32;
    TEST_PED_LIST.lock().unwrap_or_else(|e| e.into_inner()).push((ped, id));
}

/// The test peds still there: the slot still holds the entity it did (a slot of another id gives
/// 0, which the caller reads as "gone").
pub(crate) fn test_peds() -> Vec<usize> {
    let list = TEST_PED_LIST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    list.into_iter().map(|(ped, id)| if peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32 == id { ped } else { 0 }).collect()
}

/// Makes one ped of the player's own model about [`TEST_PED_AHEAD`] metres in front
/// of the player, with the game's own ped spawn, and reads back what came.
fn spawn_test_ped(base: usize, player: usize) -> Result<String, String> {
    if TEST_PEDS.load(Relaxed) as u32 >= TEST_PEDS_MAX {
        return Err(format!("Already made {TEST_PEDS_MAX} test peds this run (each takes a slot; restart the game for more)."));
    }
    let (pos, fwd) = player_world(player).ok_or("the player's position cannot be read")?;
    let (hash, index) = own_model(base, SwapOptions::load().model)?;
    type Ready = unsafe extern "system" fn(u32) -> u8;
    // SAFETY: the game's own check (compared at load); only read, and logged. It tests bit 3
    // of the model's flag byte (+0x84 of its info), which the game's population spawns ask
    // and a main character's model does not have (the player's own, index 4652, read
    // false on 2026-12-02): it is not "the model is loaded", so it does not stop the spawn.
    let population_flag = unsafe { game::<Ready>(base, MODEL_READY)(index & NO_MODEL) } & 1 != 0;
    let len = (fwd[0] * fwd[0] + fwd[1] * fwd[1]).sqrt().max(1e-3);
    let at = Position([pos[0] + fwd[0] / len * TEST_PED_AHEAD, pos[1] + fwd[1] / len * TEST_PED_AHEAD, pos[2], 0.0]);
    let mut req = PedRequest([0u8; 0x200]);
    let r = req.0.as_mut_ptr();
    type InitAt = unsafe extern "system" fn(*mut u8);
    // SAFETY (the calls and writes below): the game's own request initialisers
    // (compared at load) on a buffer larger than the request the game builds
    // (0x168 bytes), then the fields its player builder sets, in its order.
    unsafe {
        game::<InitAt>(base, REQUEST_INIT_54)(r.add(0x54));
        game::<InitAt>(base, REQUEST_INIT_84)(r.add(0x84));
        let w32 = |off: usize, v: u32| r.add(off).cast::<u32>().write_unaligned(v);
        let w64 = |off: usize, v: u64| r.add(off).cast::<u64>().write_unaligned(v);
        w32(0xc, 0x3f_ffff);
        w64(0xa0, 0x10_0000_0000);
        w32(0xa8, 0);
        w64(0xf8, 0);
        w32(0x104, 0);
        w32(0x10c, 0x1_ffff);
        w64(0x110, 0);
        w64(0x120, 0);
        w32(0x128, 0x1_ffff);
        for off in (0x130..0x150).step_by(8) {
            w64(off, 0);
        }
        w32(0x150, 0);
        w64(0x15c, 0x1_ffff);
        w32(0x164, 0x1_ffff);
        game::<InitAt>(base, REQUEST_INIT)(r);
        r.cast::<u16>().write_unaligned(1);
        *r.add(8) = 1;
        *r.add(9) = 0; // not the player (the game's player builder sets 2)
        // The ped's transform: rows right, forward, up and the position (what `+0xb4a300` copies
        // into the ped, +0x40 to +0x70, and cuts into a cell). The first try left the position
        // row empty, as the player builder does (it moves the player afterwards), and the game
        // put the ped at the origin, 6014 m away (2026-12-02). The ped faces the player.
        let (fx, fy) = (-fwd[0] / len, -fwd[1] / len);
        let identity: [f32; 16] =
            [fy, -fx, 0.0, 0.0, fx, fy, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, at.0[0], at.0[1], at.0[2], 0.0];
        std::ptr::copy_nonoverlapping(identity.as_ptr().cast::<u8>(), r.add(0x10), 64);
        w32(0x50, 0);
        w32(0x78, 0xffff_ffff);
        *r.add(0x60) = 1;
    }
    tracing::info!(
        hash = format_args!("{hash:#018x}"),
        model_index = index & NO_MODEL,
        population_flag,
        x = at.0[0],
        y = at.0[1],
        z = at.0[2],
        "title cheats: spawning a test ped (the game's complete ped spawn, +0x24a6520)"
    );
    let desc = prepare_descriptor(base, index & NO_MODEL);
    type Spawn = unsafe extern "system" fn(u32, *const Descriptor, *const u8) -> usize;
    // SAFETY: the game's complete ped spawn (compared at load, with the functions it calls)
    // with the arguments its own player creation passes (the model index, a position, a
    // request built as its builder does), on the game's update; the request's flag byte is 0, so
    // the ped does not become the player.
    let ped = unsafe { game::<Spawn>(base, PED_SPAWN_FULL)(index & NO_MODEL, &desc, r) };
    TEST_PEDS.fetch_add(1, Relaxed);
    if ped == 0 {
        return Err("The game's ped spawn returned no ped (it refused, or the model or the pool was not ready).".to_owned());
    }
    keep_test_ped(ped);
    dump_ped("player", player);
    dump_ped("made", ped);
    let same_class = peek(ped, 8) == peek(player, 8);
    let there = player_world(ped);
    tracing::info!(ped = format_args!("{ped:#x}"), same_class, position = ?there.map(|p| p.0), "title cheats: the game made a ped");
    Ok(match there {
        Some((p, _)) => format!(
            "The game made a ped at {ped:#x} (same class as the player: {same_class}), {:.1} m from where you stand.",
            ((p[0] - pos[0]).powi(2) + (p[1] - pos[1]).powi(2)).sqrt()
        ),
        None => format!("The game made a ped at {ped:#x} (same class as the player: {same_class}); its position could not be read back."),
    })
}

/// Logs the first 0x300 bytes of a ped, 32 bytes a line, for comparing a ped made here with the
/// player's (the made one is not drawn: the difference is what the game's own creation sets
/// after the spawn). Zero lines are left out.
pub(crate) fn dump_ped(label: &str, ped: usize) {
    for row in 0..0x300 / 32 {
        let at = row * 32;
        let words: Vec<u64> = (0..4).map(|i| peek(ped + at + i * 8, 8).unwrap_or(0)).collect();
        if words.iter().any(|w| *w != 0) {
            tracing::info!("title cheats: ped dump {label} +{at:#05x}: {:016x} {:016x} {:016x} {:016x}", words[0], words[1], words[2], words[3]);
        }
    }
    // What the ped's +0x20 and +0x28 point to (per-model data, as far as is known), 0x80 bytes.
    for field in [0x20usize, 0x28] {
        let obj = peek(ped + field, 8).unwrap_or(0) as usize;
        if obj < 0x10000 {
            continue;
        }
        for row in 0..4 {
            let at = row * 32;
            let w: Vec<u64> = (0..4).map(|i| peek(obj + at + i * 8, 8).unwrap_or(0)).collect();
            tracing::info!("title cheats: ped dump {label} [+{field:#x}]+{at:#04x}: {:016x} {:016x} {:016x} {:016x}", w[0], w[1], w[2], w[3]);
        }
    }
}

/// A real pedestrian of the game's that stands for a remote player: the player's id in the
/// session, where to keep it, and the pedestrian taken (its address and entity id; 0: none yet).
#[derive(Clone, Copy)]
struct Puppet {
    player: u8,
    /// The AI change of `task=` was made for this ped.
    tasked: usize,
    target: [f32; 3],
    /// The remote player's heading (radians, `atan2` of the forward row's y and x).
    heading: f32,
    /// The remote player's speed (m/s).
    speed: f32,
    ped: usize,
    ped_id: u32,
    /// In a car: which one (and so which seat).
    seat: Option<SeatIn>,
    /// The vehicle its pedestrian was put in (0: none), and when that was asked.
    seated_in: usize,
    seat_asked_ms: u64,
    /// When a seated one's own driving was last cleared ([`SwapOptions::seat_task`]).
    calmed_ms: u64,
    /// Seatings refused in a row (a stand-in the game keeps refusing is let go for another).
    refusals: u32,
    /// The seat asked for in `seated_in` (held for it while it climbs in).
    seat_index: u32,
    /// When it was put beside the vehicle to be seated (0: not).
    brought_ms: u64,
    /// Given `walk_task` (its player moves), not `task`.
    walking: bool,
    /// When its speed was last over the walk threshold (ms since start): it keeps walking a
    /// moment after, through the zero speeds a sender reading faster than its game moves sends.
    fast_ms: u64,
}

/// Where a remote player sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeatIn {
    /// Driving the car made for them.
    OwnCar,
    /// In ours (a passenger).
    Ours,
    /// Driving ours (we ride with them).
    OursDriving,
    /// A passenger in the car made for another remote player.
    With(u8),
}

static PUPPETS: std::sync::Mutex<Vec<Puppet>> = std::sync::Mutex::new(Vec::new());
/// The remote player the next swapped spawn is for (-1: none, a SPAWN press), and when it
/// was asked.
static SWAP_FOR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static SWAP_FOR_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Turns `ped` to `heading` (radians, as the multiplayer mod reads it from the forward row):
/// its right and forward rows (`+0x40`, `+0x50`) written as the game keeps them, the up row and
/// the position left.
fn face_ped(ped: usize, heading: f32) {
    let (s, c) = heading.sin_cos();
    let rows: [(usize, [f32; 3]); 2] = [(0x40, [s, -c, 0.0]), (0x50, [c, s, 0.0])];
    for (off, v) in rows {
        for (i, x) in v.iter().enumerate() {
            // SAFETY: a live ped of the game's (checked by the caller this tick), its matrix rows.
            unsafe { ((ped + off + i * 4) as *mut f32).write_volatile(*x) };
        }
    }
}
static PUPPET_COUNT: AtomicUsize = AtomicUsize::new(0);
/// How near the target a pedestrian has to be to be taken for it (metres).
const PUPPET_TAKE_M: f32 = 40.0;

/// `VICTORY_MP_PUPPETS=1`, with the placement function's code checked at load (the
/// Cheats tab on, as for every cheat).
fn puppets_allowed() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VICTORY_MP_PUPPETS").is_ok_and(|v| v.trim() == "1"))
        && ALLOWED.get().is_some_and(|a| a.iter().any(|(c, r)| *c == Cheat::PullPed && r.is_ok()))
}

/// The remote players to stand for (id and world position), from the multiplayer mod (about
/// every 50 ms): each gets a pedestrian of the game's, put at its position by the cheats' tick on
/// the game's update; a player no longer in the list lets its pedestrian go.
pub(crate) fn set_puppets(targets: Vec<(u8, [f32; 3], f32, f32, Option<SeatIn>)>) {
    if !puppets_allowed() {
        return;
    }
    let mut puppets = PUPPETS.lock().unwrap_or_else(|e| e.into_inner());
    // A player gone (left the session, or out of range): their stand-in is removed.
    puppets.retain(|p| {
        let keep = targets.iter().any(|t| t.0 == p.player);
        if !keep && p.ped != 0 {
            LEFT_PEDS.lock().unwrap_or_else(|e| e.into_inner()).push((p.ped, p.ped_id));
        }
        keep
    });
    for (player, target, heading, speed, seat) in targets {
        match puppets.iter_mut().find(|p| p.player == player) {
            Some(p) => {
                p.target = target;
                p.heading = heading;
                p.speed = speed;
                p.seat = seat;
            }
            None => puppets.push(Puppet { player, target, heading, speed, ped: 0, ped_id: 0, tasked: 0, seat, seated_in: 0, seat_asked_ms: 0, calmed_ms: 0, refusals: 0, seat_index: u32::MAX, brought_ms: 0, walking: false, fast_ms: 0 }),
        }
    }
    PUPPET_COUNT.store(puppets.len(), Relaxed);
    set_ticking(!puppets.is_empty() || GOD.load(Relaxed) || PULL_PED.load(Relaxed) != 0);
}

/// Where this player's stand-in is drawn (its own position, for the name tag over it), while
/// it is within 10 m of where the player is (one just made may be far off).
pub(crate) fn puppet_pos(player: u8) -> Option<[f32; 3]> {
    if PUPPET_COUNT.load(Relaxed) == 0 {
        return None;
    }
    let (ped, id, target) = PUPPETS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|p| p.player == player && p.ped != 0).map(|p| (p.ped, p.ped_id, p.target))?;
    let class = peek(BASE.load(Relaxed) + PLAYER_PED, 8).and_then(|p| peek(p as usize, 8))?;
    if peek(ped, 8) != Some(class) || peek(ped + ENTITY_ID, 4) != Some(u64::from(id)) {
        return None;
    }
    let (at, _) = player_world(ped)?;
    (((at[0] - target[0]).powi(2) + (at[1] - target[1]).powi(2)).sqrt() < 10.0).then_some(at)
}

/// The name tags' camera lag in drawn frames (`camera_lag=` in `mpspawn.txt`).
pub(crate) fn camera_lag() -> usize {
    SwapOptions::live().camera_lag
}

/// Whether a pedestrian of the game's stands for this player now.
pub(crate) fn puppet_active(player: u8) -> bool {
    PUPPET_COUNT.load(Relaxed) != 0 && PUPPETS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p.player == player && p.ped != 0)
}

fn assigned_peds() -> Vec<usize> {
    PUPPETS.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|p| p.ped).filter(|p| *p != 0).collect()
}

/// The game's update puts each puppet's pedestrian at its target (every [`PULL_EVERY_MS`]); one
/// that has no pedestrian yet, or whose pedestrian the game removed or changed, takes the nearest
/// free one.
fn puppet_tick(base: usize) {
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    if player == 0 {
        return;
    }
    // (A debugging aid: `tp_player=x,y,z` in the live settings puts the player there once.)
    {
        static DONE: std::sync::Mutex<Option<[f32; 3]>> = std::sync::Mutex::new(None);
        let want = SwapOptions::live().tp_player;
        let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = want
            && *done != Some(at)
        {
            *done = Some(at);
            put_ped(base, player, at);
            // With the vehicles nearest there (model, metres off): models to test with.
            let mut near: Vec<(f32, u64)> = live_vehicles(base)
                .into_iter()
                .filter_map(|v| {
                    let (vp, _) = player_world(v.0)?;
                    let hash = peek(v.0 + 0x20, 8).and_then(|i| peek(i as usize + 0x60, 8))?;
                    Some((((vp[0] - at[0]).powi(2) + (vp[1] - at[1]).powi(2)).sqrt(), hash))
                })
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            near.truncate(8);
            tracing::info!(?at, near = ?near.iter().map(|n| format!("{:#018x}:{:.0}m", n.1, n.0)).collect::<Vec<_>>(), "title cheats: the player was put where the settings say (tp_player)");
        }
    }
    let class = peek(player, 8);
    // Stand-ins of players who left: removed, when still the same ped of the game's.
    for (ped, id) in std::mem::take(&mut *LEFT_PEDS.lock().unwrap_or_else(|e| e.into_inner())) {
        if ped != player && peek(ped, 8) == class && peek(ped + ENTITY_ID, 4) == Some(u64::from(id)) {
            delete_entity(base, ped);
            tracing::info!(ped = format_args!("{ped:#x}"), id, "multiplayer: a player left; their character is removed");
        }
    }
    let mut mine: Vec<Puppet> = PUPPETS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if mine.is_empty() {
        return;
    }
    for i in 0..mine.len() {
        // Seating can give a stand-in a new entity id (same object, still in its seat): kept.
        if mine[i].ped != 0
            && mine[i].seated_in != 0
            && peek(mine[i].ped, 8) == class
            && peek(mine[i].ped + ENTITY_ID, 4) != Some(u64::from(mine[i].ped_id))
            && sits_in(base, mine[i].ped, mine[i].seated_in)
        {
            let id = peek(mine[i].ped + ENTITY_ID, 4).unwrap_or(0) as u32;
            tracing::info!(player = mine[i].player, ped = format_args!("{:#x}", mine[i].ped), was = mine[i].ped_id, id, "multiplayer: a seated stand-in has a new entity id; kept");
            mine[i].ped_id = id;
        }
        // A seated stand-in gone from its place: the game may have moved it (the same entity id
        // elsewhere in the pool); it is followed there.
        if mine[i].ped != 0
            && mine[i].seated_in != 0
            && (peek(mine[i].ped, 8) != class || peek(mine[i].ped + ENTITY_ID, 4) != Some(u64::from(mine[i].ped_id)))
        {
            let moved = class.and_then(|k| ped_by_id(base, k, mine[i].ped_id));
            tracing::info!(
                player = mine[i].player,
                was = format_args!("{:#x}", mine[i].ped),
                id = mine[i].ped_id,
                moved_to = ?moved.map(|m| format!("{m:#x}")),
                still_seated = moved.is_some_and(|m| sits_in(base, m, mine[i].seated_in)),
                "multiplayer: a seated stand-in is not where it was"
            );
            if let Some(m) = moved {
                mine[i].ped = m;
            } else {
                // Gone for good while it sat: the game goes on counting it in its seat, which no
                // one can take again. A remote driver's car is made anew (the others in it are
                // seated again in the new one).
                // (Only for the driver's seat: a passenger's is passed over, and making the car
                // anew removes everyone in it.)
                let owner = match mine[i].seat {
                    Some(SeatIn::OwnCar) => Some(mine[i].player),
                    _ => None,
                };
                if let Some(o) = owner
                    && car_of(o) == mine[i].seated_in
                {
                    remake_car(o);
                }
                mine[i].seated_in = 0;
            }
        }
        let p = mine[i];
        let valid = p.ped != 0
            && peek(p.ped, 8) == class
            && peek(p.ped + ENTITY_ID, 4) == Some(u64::from(p.ped_id))
            && peek(p.ped + 0x28, 8).unwrap_or(0) != 0;
        if !valid {
            if p.ped != 0 {
                tracing::info!(
                    player = p.player,
                    class_same = peek(p.ped, 8) == class,
                    id_same = peek(p.ped + ENTITY_ID, 4) == Some(u64::from(p.ped_id)),
                    w28 = ?peek(p.ped + 0x28, 8).map(|v| format!("{v:#x}")),
                    "title cheats: a puppet's pedestrian was removed or changed by the game; taking another"
                );
            }
            let opts = SwapOptions::live();
            if opts.story && victory_loader::spawn_hook::hooked() == Some(Ok(())) {
                mine[i].ped = 0;
                // One swapped spawn at a time, given 30 s to come.
                let asked = SWAP_FOR_AT.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at.elapsed() < Duration::from_secs(30));
                if !asked || SWAP_FOR.load(Relaxed) < 0 {
                    SWAP_WANT_DRIVER.store(p.seat == Some(SeatIn::OwnCar) && opts.driver_from == "traffic", Relaxed);
                    SWAP_FOR.store(i32::from(p.player), Relaxed);
                    *SWAP_FOR_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
                    match ask_test_spawn() {
                        Ok(_) => tracing::info!(player = p.player, "title cheats: a story character asked for, for a remote player (the game's next walker becomes it)"),
                        Err(why) => {
                            SWAP_FOR.store(-1, Relaxed);
                            tracing::info!(player = p.player, why = %why, "title cheats: no story character for a remote player");
                        }
                    }
                }
                continue;
            }
            let mut taken = assigned_peds();
            taken.extend(mine.iter().map(|m| m.ped));
            let pulled = PULL_PED.load(Relaxed);
            taken.push(pulled);
            match nearest_pedestrian(base, player, p.target, PUPPET_TAKE_M, &taken) {
                Some((ped, was)) => {
                    let id = peek(ped + ENTITY_ID, 4).unwrap_or(0) as u32;
                    tracing::info!(player = p.player, ped = format_args!("{ped:#x}"), id, was_m = was, "title cheats: a pedestrian of the game's stands for a remote player");
                    mine[i].ped = ped;
                    mine[i].ped_id = id;
                    mine[i].seated_in = 0;
                }
                None => {
                    mine[i].ped = 0;
                    continue;
                }
            }
        }
        // Driving: the stand-in is a driver the game made sitting in its car (a swapped traffic
        // driver); that car is the remote player's (`car_tick` moves it). A stand-in on foot is
        // let go so a driver is swapped in for it.
        if mine[i].seat == Some(SeatIn::OwnCar) && SwapOptions::live().driver_from == "traffic" {
            let car = puppet_car(mine[i].player);
            if car == 0 {
                let ped_at = player_world(mine[i].ped).map(|(p, _)| p);
                let found = ped_at.and_then(|at| {
                    live_vehicles(base).into_iter().find(|v| {
                        player_world(v.0).is_some_and(|(vp, _)| ((vp[0] - at[0]).powi(2) + (vp[1] - at[1]).powi(2) + (vp[2] - at[2]).powi(2)).sqrt() < 3.0)
                    })
                });
                match found {
                    Some((v, id, class)) if SWAPPED_AS_DRIVER.load(Relaxed) == mine[i].ped => {
                        set_puppet_car(mine[i].player, v, id, class);
                        tracing::info!(player = mine[i].player, ped = format_args!("{:#x}", mine[i].ped), vehicle = format_args!("{v:#x}"), "multiplayer: a remote driver's stand-in sits in a car of the game's traffic; that car is theirs now");
                    }
                    _ if millis_since_start().saturating_sub(mine[i].seat_asked_ms) > 20_000 => {
                        // On foot, or a swapped driver whose car did not come with it (in 20 s):
                        // let it go; another traffic driver is asked for.
                        mine[i].seat_asked_ms = millis_since_start();
                        mine[i].ped = 0;
                        mine[i].ped_id = 0;
                        tracing::info!(player = mine[i].player, "multiplayer: a remote player drives: a traffic driver is asked for as their stand-in");
                    }
                    _ => {
                        if SWAPPED_AS_DRIVER.load(Relaxed) == mine[i].ped {
                            static SAID: AtomicUsize = AtomicUsize::new(0);
                            if SAID.swap(mine[i].ped, Relaxed) != mine[i].ped {
                                let nearest = ped_at.and_then(|at| {
                                    live_vehicles(base)
                                        .into_iter()
                                        .filter_map(|v| player_world(v.0).map(|(vp, _)| ((vp[0] - at[0]).powi(2) + (vp[1] - at[1]).powi(2) + (vp[2] - at[2]).powi(2)).sqrt()))
                                        .min_by(f32::total_cmp)
                                });
                                tracing::info!(player = mine[i].player, ped = format_args!("{:#x}", mine[i].ped), at = ?ped_at, nearest_vehicle_m = ?nearest, "multiplayer: a swapped driver with no car within 3 m (yet)");
                            }
                        }
                    }
                }
            }
            continue;
        }
        // A passenger: put in its seat once (by the game's own warp), then left to the car.
        if let Some(seat) = mine[i].seat {
            let vehicle = match seat {
                SeatIn::Ours | SeatIn::OursDriving => peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize,
                SeatIn::OwnCar => car_of(mine[i].player),
                SeatIn::With(other) => car_of(other),
            };
            // How far the ped is from the vehicle: on it, it is where the vehicle is.
            let (gap, at) = match (player_world(mine[i].ped), player_world(vehicle)) {
                (Some((p, _)), Some((v, _))) => (((p[0] - v[0]).powi(2) + (p[1] - v[1]).powi(2)).sqrt(), v),
                _ => (f32::MAX, [0.0; 3]),
            };
            // Asked before but not sitting in it 10 s later (its seat record says): asked again.
            let now_ms = millis_since_start();
            if mine[i].seated_in == vehicle && !sits_in(base, mine[i].ped, vehicle) && now_ms.saturating_sub(mine[i].seat_asked_ms) > 10_000 {
                let c = seat_component(base, mine[i].ped);
                tracing::info!(
                    player = mine[i].player,
                    ped = format_args!("{:#x}", mine[i].ped),
                    component = format_args!("{c:#x}"),
                    flags = ?(c != 0).then(|| peek(c + SEAT_FLAGS, 8)).flatten().map(|v| format!("{v:#x}")),
                    sat_in = ?(c != 0).then(|| peek(c + SEAT_VEHICLE, 8)).flatten().map(|v| format!("{v:#x}")),
                    driven = ?(c != 0).then(|| peek(c + SEAT_DRIVEN, 8)).flatten().map(|v| format!("{v:#x}")),
                    "multiplayer: a seated stand-in is not in its seat any more; asked again"
                );
                mine[i].seated_in = 0;
            }
            if vehicle != 0 && mine[i].seated_in != vehicle {
                // Far away: put a few metres off first; nearer, the game has the ped walk to the
                // vehicle and climb in by itself.
                // Far off (a stand-in is often made a few hundred metres away): brought beside the
                // vehicle and given a few seconds there first. One seated from far away is culled
                // by the game a moment later and its seat stays taken (2026-12-04); one put there
                // and seated at once is refused.
                if gap > 30.0 && at != [0.0; 3] {
                    put_ped(base, mine[i].ped, [at[0] + 4.0, at[1], at[2]]);
                    keep_tasked(base, mine[i].ped);
                    mine[i].brought_ms = now_ms;
                    continue;
                }
                if now_ms.saturating_sub(mine[i].brought_ms) < SwapOptions::live().seat_wait_ms {
                    continue;
                }
                // A passenger waits beside the car until a remote driver of it sits at the wheel:
                // one seated in a car with no driver yet was removed by the game at once, every
                // time (2026-12-04).
                let driver_out = |m: &Puppet| m.ped == 0 || !sits_in(base, m.ped, vehicle);
                let wait_for_driver = match seat {
                    SeatIn::With(o) => mine.iter().any(|m| m.player == o && m.seat == Some(SeatIn::OwnCar) && driver_out(m)),
                    SeatIn::Ours => mine.iter().any(|m| m.seat == Some(SeatIn::OursDriving) && driver_out(m)),
                    SeatIn::OwnCar | SeatIn::OursDriving => false,
                };
                if wait_for_driver {
                    continue;
                }
                mine[i].seat_asked_ms = now_ms;
                let opts = SwapOptions::live();
                // The driver's seat for the car's own driver; the others in turn from the front
                // passenger's, by player id (the same in every game of the session).
                // (Ours: never the local player's seat; none the vehicle lacks.)
                let mine_seat = if matches!(seat, SeatIn::Ours | SeatIn::OursDriving) { local_seat(base).map(|s| s.1) } else { None };
                let index = if matches!(seat, SeatIn::OwnCar | SeatIn::OursDriving) {
                    Some(opts.seat_driver)
                } else {
                    // The first seat no one else has: not ours, not one asked for by another
                    // remote player's stand-in. (The seat component's own number did not match
                    // the number asked for, 2026-12-04: a free seat was passed over; not used.)
                    let others: Vec<u32> = mine
                        .iter()
                        .enumerate()
                        .filter(|(j, m)| *j != i && m.ped != 0 && m.seated_in == vehicle)
                        .map(|(_, m)| m.seat_index)
                        .collect();
                    (opts.seat_passenger..=SEAT_MAX).find(|k| Some(*k) != mine_seat && !seat_bad(vehicle, *k) && !others.contains(k))
                };
                let Some(index) = index else {
                    // No seat left: stands beside the vehicle (on its right, 2.5 m off).
                    let fwd = player_world(vehicle).map_or([0.0, 1.0, 0.0], |(_, f)| f);
                    put_ped(base, mine[i].ped, [at[0] + fwd[1] * 2.5, at[1] - fwd[0] * 2.5, at[2]]);
                    keep_tasked(base, mine[i].ped);
                    continue;
                };
                // (Refused, or a driver's seat that did not take: asked again in 10 s; a passenger
                // whose seat is missing or taken goes on to the next seat at once.)
                let got = seat_ped(base, mine[i].ped, vehicle, index);
                mine[i].seat_index = index;
                if got == Seated::Refused {
                    // (Not left half in at a door: it stands beside the vehicle until asked again.)
                    let fwd = player_world(vehicle).map_or([0.0, 1.0, 0.0], |(_, f)| f);
                    put_ped(base, mine[i].ped, [at[0] + fwd[1] * 2.5, at[1] - fwd[0] * 2.5, at[2]]);
                    TASKED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _)| *p != mine[i].ped_id);
                    keep_tasked(base, mine[i].ped);
                }
                if got != Seated::NoSeat || matches!(seat, SeatIn::OwnCar | SeatIn::OursDriving) {
                    mine[i].seated_in = vehicle;
                }
                // Refused three times in a row (a stand-in left in a state the game will not seat,
                // as one that sat in a vehicle the game removed): another stand-in is taken.
                // (Counted until it sits: a seat found missing on the way does not reset it.)
                mine[i].refusals = match got {
                    Seated::Refused => mine[i].refusals + 1,
                    Seated::Sat => 0,
                    Seated::NoSeat => mine[i].refusals,
                };
                if mine[i].refusals >= 3 {
                    tracing::info!(player = mine[i].player, ped = format_args!("{:#x}", mine[i].ped), "multiplayer: the game keeps refusing to seat a remote player's stand-in; another is taken");
                    mine[i].refusals = 0;
                    mine[i].seated_in = 0;
                    mine[i].ped = 0;
                    mine[i].ped_id = 0;
                }
            }
            // Seated: its own driving (or wandering) cleared every second; the `task=` it had on
            // foot is given again when it gets out.
            // (Only a driver's, which would drive off: front passengers went within a second of
            // sitting while theirs was cleared too, 2026-12-04.)
            if vehicle != 0
                && matches!(seat, SeatIn::OwnCar | SeatIn::OursDriving)
                && mine[i].seated_in == vehicle
                && now_ms.saturating_sub(mine[i].calmed_ms) > 1000
                && sits_in(base, mine[i].ped, vehicle)
            {
                mine[i].calmed_ms = now_ms;
                give_tasks(base, mine[i].ped, &SwapOptions::live().seat_task);
                TASKED.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _)| *p != mine[i].ped_id);
            }
            continue;
        }
        mine[i].seated_in = 0;
        let opts = SwapOptions::live();
        let far = player_world(mine[i].ped).map_or(f32::MAX, |(at, _)| ((at[0] - mine[i].target[0]).powi(2) + (at[1] - mine[i].target[1]).powi(2)).sqrt());
        if !opts.follow || far > opts.snap {
            put_ped(base, mine[i].ped, mine[i].target);
        }
        // Moving: the game's walk; standing (below half the speed it starts at): `task=`.
        let was_walking = mine[i].walking;
        let now_ms = millis_since_start();
        let fast = mine[i].speed > if was_walking { opts.walk_from * 0.5 } else { opts.walk_from };
        if fast {
            mine[i].fast_ms = now_ms;
        }
        mine[i].walking = !opts.walk_task.is_empty() && (fast || (was_walking && now_ms.saturating_sub(mine[i].fast_ms) < WALK_HOLD_MS));
        if mine[i].walking != was_walking {
            tracing::info!(player = mine[i].player, ped = format_args!("{:#x}", mine[i].ped), walking = mine[i].walking, speed = mine[i].speed, "multiplayer: a remote player's stand-in walks or stands");
        }
        keep_tasked_with(base, mine[i].ped, if mine[i].walking { &opts.walk_task } else { &opts.task });
        if opts.follow {
            follow(base, mine[i].ped, mine[i].target, mine[i].speed, far);
        }
        let pokes = if mine[i].speed > 0.3 { &opts.move_poke } else { &opts.idle_poke };
        if !pokes.is_empty() {
            poke_ped(base, mine[i].ped, pokes, mine[i].speed, mine[i].heading);
        }
        if SwapOptions::live().face {
            face_ped(mine[i].ped, mine[i].heading);
        }
    }
    // What was taken goes back (the player list may have changed meanwhile).
    let mut puppets = PUPPETS.lock().unwrap_or_else(|e| e.into_inner());
    for m in mine {
        if let Some(p) = puppets.iter_mut().find(|p| p.player == m.player) {
            p.ped = m.ped;
            p.ped_id = m.ped_id;
            p.tasked = m.tasked;
            p.seated_in = m.seated_in;
            p.seat_asked_ms = m.seat_asked_ms;
            p.calmed_ms = m.calmed_ms;
            p.refusals = m.refusals;
            p.seat_index = m.seat_index;
            p.brought_ms = m.brought_ms;
            p.walking = m.walking;
            p.fast_ms = m.fast_ms;
        }
    }
}

/// The pedestrian being kept next to the player (its address, 0: none), its id, and when it
/// was last put back.
static PULL_PED: AtomicUsize = AtomicUsize::new(0);
static PULL_ID: AtomicU64 = AtomicU64::new(0);
static PULL_LAST: AtomicU64 = AtomicU64::new(0);
/// `ahead` metres in front of the player and `side` to its right (the facing's right, on the ground
/// plane).
fn place_by(player: usize, ahead: f32, side: f32) -> Option<[f32; 3]> {
    let (pos, fwd) = player_world(player)?;
    let len = (fwd[0] * fwd[0] + fwd[1] * fwd[1]).sqrt().max(1e-3);
    let (fx, fy) = (fwd[0] / len, fwd[1] / len);
    // Right of (fx, fy) on the ground plane, with z up: (fy, -fx).
    Some([pos[0] + fx * ahead + fy * side, pos[1] + fy * ahead - fx * side, pos[2]])
}

/// The live ped of the game's with this entity id (`class`: the player's class word).
fn ped_by_id(base: usize, class: u64, id: u32) -> Option<usize> {
    let pool = peek(base + PED_POOL, 8)? as usize;
    let storage = peek(pool, 8)? as usize;
    let elem = peek(pool + 8, 4)? as usize;
    let capacity = peek(pool + 0xc, 4)? as usize;
    if storage == 0 || elem == 0 || elem > 0x10000 || capacity == 0 || capacity > 100_000 || id == 0 {
        return None;
    }
    (0..capacity).map(|i| storage + i * elem).find(|&p| peek(p, 8) == Some(class) && peek(p + 0x28, 8).unwrap_or(0) != 0 && peek(p + ENTITY_ID, 4) == Some(u64::from(id)))
}

/// Where the pulled pedestrian is kept: the spot 4 m ahead of the player when the button was
/// pressed (not "in front of the player's face" always: a first version followed the player's
/// facing, so she swung round with his head).
static PULL_AT: std::sync::Mutex<Option<[f32; 3]>> = std::sync::Mutex::new(None);

/// The game's "put a ped here" for `ped` at the world position `at`.
fn put_ped(base: usize, ped: usize, at: [f32; 3]) {
    type Put = unsafe extern "system" fn(usize, *const Position, u8, u8, u8);
    let position = Position([at[0], at[1], at[2], 0.0]);
    // The second flag: 1 as the player creation passes it. With 0 the placement also calls
    // `+0x52ae3f0(id)` on the ped, which may reset its movement (a placed pedestrian kept
    // walking: `VICTORY_MP_PUT_FLAG=0` to try).
    let flag = SwapOptions::live().putflag;
    // SAFETY: the game's own placement (compared at load) with the arguments its player
    // creation passes (the ped, a position, 1, 1, 0), on the game's update.
    unsafe { game::<Put>(base, PUT_PED)(ped, &position, 1, flag, 0) };
}

/// The nearest ordinary pedestrian of the game's within [`PULL_RANGE_M`] of `player`: not the
/// player, of its class, with its intelligence object (`+0x28`, the ones that are drawn and
/// walk about), and an id.
fn nearest_pedestrian(base: usize, player: usize, pos: [f32; 3], range: f32, exclude: &[usize]) -> Option<(usize, f32)> {
    let pool = peek(base + PED_POOL, 8)? as usize;
    let storage = peek(pool, 8)? as usize;
    let elem = peek(pool + 8, 4)? as usize;
    let capacity = peek(pool + 0xc, 4)? as usize;
    if storage == 0 || elem == 0 || elem > 0x10000 || capacity == 0 || capacity > 100_000 {
        return None;
    }
    let class = peek(player, 8)?;
    let mut best: Option<(usize, f32)> = None;
    for i in 0..capacity {
        let p = storage + i * elem;
        if p == player || exclude.contains(&p) || peek(p, 8) != Some(class) || peek(p + 0x28, 8).unwrap_or(0) == 0 || peek(p + ENTITY_ID, 4).unwrap_or(0) == 0 {
            continue;
        }
        let Some((at, _)) = player_world(p) else { continue };
        let d = ((at[0] - pos[0]).powi(2) + (at[1] - pos[1]).powi(2) + (at[2] - pos[2]).powi(2)).sqrt();
        if d <= range && best.is_none_or(|(_, b)| d < b) {
            best = Some((p, d));
        }
    }
    best
}

/// Where the pulled pedestrian is kept: [`TEST_PED_AHEAD`] metres in front of the player.
fn pull_target(player: usize) -> Option<[f32; 3]> {
    let (pos, fwd) = player_world(player)?;
    let len = (fwd[0] * fwd[0] + fwd[1] * fwd[1]).sqrt().max(1e-3);
    Some([pos[0] + fwd[0] / len * TEST_PED_AHEAD, pos[1] + fwd[1] / len * TEST_PED_AHEAD, pos[2]])
}

/// The Cheats tab's click: take the nearest pedestrian and keep it in front of the player; pressed
/// again, let it go.
fn pull_ped(base: usize, player: usize) -> Result<String, String> {
    if PULL_PED.swap(0, Relaxed) != 0 {
        set_ticking(GOD.load(Relaxed));
        return Ok("Let go: the pedestrian is the game's again.".to_owned());
    }
    let (pos, _) = player_world(player).ok_or("the player's position cannot be read")?;
    let (ped, was) = nearest_pedestrian(base, player, pos, PULL_RANGE_M, &assigned_peds()).ok_or_else(|| format!("No ordinary pedestrian within {PULL_RANGE_M:.0} m (stand where people are)."))?;
    let target = pull_target(player).ok_or("the player's position cannot be read")?;
    let id = peek(ped + ENTITY_ID, 4).unwrap_or(0);
    tracing::info!(ped = format_args!("{ped:#x}"), id, was_m = was, x = target[0], y = target[1], z = target[2], "title cheats: moving a pedestrian next to the player (the game's placement, +0x52ae150)");
    put_ped(base, ped, target);
    *PULL_AT.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);
    PULL_ID.store(id, Relaxed);
    PULL_LAST.store(millis_since_start(), Relaxed);
    PULL_PED.store(ped, Relaxed);
    set_ticking(true);
    let now = player_world(ped).map(|(p, _)| ((p[0] - target[0]).powi(2) + (p[1] - target[1]).powi(2)).sqrt());
    Ok(format!(
        "Moved the pedestrian {was:.0} m away (id {id}) to {TEST_PED_AHEAD:.0} m in front of you ({} off the target) and keeping it at that spot; press again to let go.",
        now.map_or("not read back".to_owned(), |d| format!("{d:.1} m"))
    ))
}

/// The game's update re-places the pulled pedestrian (every [`PULL_EVERY_MS`]), while it is still
/// the one that was taken: the same slot, class and id, and its intelligence object.
fn pull_tick(base: usize) {
    pull_single_tick(base);
    puppet_tick(base);
}

fn pull_single_tick(base: usize) {
    let ped = PULL_PED.load(Relaxed);
    if ped == 0 {
        return;
    }
    let player = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    let stop = |why: &str| {
        PULL_PED.store(0, Relaxed);
        set_ticking(GOD.load(Relaxed));
        tracing::info!(why, "title cheats: the pulled pedestrian is let go");
        feed::cheat_outcome(Cheat::PullPed, Outcome::Refused, format!("Let go: {why}"));
    };
    if player == 0 {
        return stop("no player");
    }
    let same = peek(ped, 8) == peek(player, 8)
        && peek(ped + ENTITY_ID, 4) == Some(PULL_ID.load(Relaxed))
        && peek(ped + 0x28, 8).unwrap_or(0) != 0;
    if !same {
        return stop("the game removed or changed that pedestrian");
    }
    let Some(target) = *PULL_AT.lock().unwrap_or_else(|e| e.into_inner()) else { return };
    put_ped(base, ped, target);
    keep_tasked(base, ped);
}

/// The free slots of the pool the spawner checks.
fn spawn_pool_free(base: usize) -> Option<i64> {
    let pool = peek(base + SPAWN_POOL, 8)? as usize;
    Some(peek(pool + 0xc, 4)? as u32 as i64 - peek(pool + 0x10, 4)? as u32 as i64)
}

#[repr(C, align(16))]
struct VehicleSpawnDesc {
    bytes: [u8; 0x740],
}

impl VehicleSpawnDesc {
    fn write_u8(&mut self, off: usize, v: u8) {
        self.bytes[off] = v;
    }
    fn write_u16(&mut self, off: usize, v: u16) {
        self.bytes[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn write_u32(&mut self, off: usize, v: u32) {
        self.bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn write_u64(&mut self, off: usize, v: u64) {
        self.bytes[off..off + 8].copy_from_slice(&v.to_le_bytes());
    }
    fn write_f32(&mut self, off: usize, v: f32) {
        self.bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
}

/// Callback fired by `VEHFACTORY_QueueAsyncVehicleSpawn` once the vehicle is
/// instantiated on the game thread. Unlike `CHEAT_PlaceSpawnedVehicleCallback`,
/// this does NOT freeze the vehicle 2 m in the air via `FUN_141cc8570` / `comp+0xe0 |= 2`.
extern "system" fn on_vehicle_spawned(capture: *const u32, _req_id: i32, vehicle: usize) {
    let _ = std::panic::catch_unwind(|| {
        if vehicle == 0 {
            return;
        }
        let base = BASE.load(Relaxed);
        let warp_in = !capture.is_null() && unsafe { *capture } != 0;
        if let Some(id) = peek(vehicle + ENTITY_ID, 4) {
            LAST_SPAWNED_VEH_ID.store(id as u32, Relaxed);
        }
        // Guarantee the vehicle is NOT frozen (`entity + 0xe8` bit 0).
        if let Some(flags) = peek(vehicle + ENTITY_FROZEN_BYTE, 1)
            && flags & 1 != 0
        {
            unsafe {
                let p = (vehicle + ENTITY_FROZEN_BYTE) as *mut u8;
                std::ptr::write_volatile(p, (flags as u8) & !1);
            }
        }
        if warp_in && base != 0 {
            let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
            if ped != 0 {
                type WarpSeat = unsafe extern "system" fn(usize, usize, u8, i32);
                // Seat 0 = driver seat (verified in `FUN_144c03030` -> `FUN_144c03280`).
                unsafe { game::<WarpSeat>(base, WARP_PED_INTO_VEHICLE)(ped, vehicle, 0, 0) };
                feed::cheat_outcome(
                    Cheat::SpawnVehicle { hash: 0, warp_in: true },
                    Outcome::Applied,
                    "Spawned on ground and seated in driver seat.".to_owned(),
                );
                return;
            }
        }
        feed::cheat_outcome(
            Cheat::SpawnVehicle { hash: 0, warp_in: false },
            Outcome::Applied,
            "Spawned on ground in front of you (drivable).".to_owned(),
        );
    });
}

extern "system" fn on_vehicle_spawn_failed(_capture: *const u32) {
    let _ = std::panic::catch_unwind(|| {
        feed::cheat_outcome(
            Cheat::SpawnVehicle { hash: 0, warp_in: false },
            Outcome::Refused,
            "Vehicle factory cancelled the spawn (model busy or space blocked; try again).".to_owned(),
        );
    });
}

fn spawn_vehicle_by_hash(base: usize, ped: usize, hash: u64, warp_in: bool) -> Result<String, String> {
    if hash == 0 {
        return Err("Select a vehicle first.".to_owned());
    }
    type Lookup = unsafe extern "system" fn(u64, *mut u32, u8) -> usize;
    let mut index = NO_MODEL;
    let info = unsafe { game::<Lookup>(base, MODEL_LOOKUP)(hash, &mut index, 0) };
    let model_idx = index & NO_MODEL;
    if model_idx == NO_MODEL || info == 0 {
        return Err(format!("Model {hash:#018x} is not registered in the game right now."));
    }
    let before = spawn_pool_free(base);
    if before.is_some_and(|free| free <= 4) {
        return Err(format!("Vehicle pool is full ({} free slots).", before.unwrap_or(0)));
    }

    // Load model synchronously using the game's own streaming helper.
    let mut stream_req = [0u8; 16];
    type ReqLoad = unsafe extern "system" fn(*mut u8, u32);
    type IsLoaded = unsafe extern "system" fn(*const u8) -> u8;
    type ReleaseReq = unsafe extern "system" fn(*mut u8);
    unsafe { game::<ReqLoad>(base, STREAMING_REQUEST_LOAD)(stream_req.as_mut_ptr(), model_idx) };
    let loaded = unsafe { game::<IsLoaded>(base, STREAMING_IS_LOADED)(stream_req.as_ptr()) } != 0;
    if !loaded {
        unsafe { game::<ReleaseReq>(base, STREAMING_RELEASE_REQ)(stream_req.as_mut_ptr()) };
        return Err("Model is still streaming in — click Spawn again in a moment.".to_owned());
    }

    // Read player world position and horizontal forward direction.
    let mut player_pos = [0.0f32; 4];
    type GetPos = unsafe extern "system" fn(*mut [f32; 4]);
    unsafe { game::<GetPos>(base, PLAYER_WORLD_POS)(&mut player_pos) };

    let mut fwd_x = peek(ped + 0x50, 4).map_or(0.0, |v| f32::from_bits(v as u32));
    let mut fwd_y = peek(ped + 0x54, 4).map_or(1.0, |v| f32::from_bits(v as u32));
    let len = (fwd_x * fwd_x + fwd_y * fwd_y).sqrt();
    if len > 1e-4 {
        fwd_x /= len;
        fwd_y /= len;
    } else {
        fwd_x = 0.0;
        fwd_y = 1.0;
    }
    // Right vector orthogonal to horizontal forward (RAGE: right = fwd x up = (fwd_y, -fwd_x, 0)).
    let right_x = fwd_y;
    let right_y = -fwd_x;

    let dist = if warp_in { 4.0 } else { 6.5 };
    let spawn_x = player_pos[0] + fwd_x * dist;
    let spawn_y = player_pos[1] + fwd_y * dist;

    // Ground Z query (`FUN_140fdba70(x, y)`) + vehicle bbox bottom offset (`model_info + 0x38`),
    // matching script `CREATE_VEHICLE` (`FUN_144ab8920`).
    type GroundZ = unsafe extern "system" fn(f32, f32) -> f32;
    let ground_z = unsafe { game::<GroundZ>(base, GET_GROUND_Z)(spawn_x, spawn_y) };
    let bbox_min_z = peek(info + 0x38, 4)
        .map(|v| f32::from_bits(v as u32))
        .filter(|z| z.is_finite() && (-5.0..=0.5).contains(z))
        .unwrap_or(-0.75);
    let spawn_z = if ground_z.is_finite() && (ground_z - player_pos[2]).abs() < 25.0 {
        ground_z - bbox_min_z + 0.12
    } else {
        player_pos[2] - bbox_min_z + 0.25
    };

    // Build script-style vehicle spawn descriptor (NOT frozen, NOT 2m in air!).
    let mut desc = VehicleSpawnDesc { bytes: [0u8; 0x740] };
    type DescInit = unsafe extern "system" fn(*mut u8);
    type DescClean1 = unsafe extern "system" fn(*mut u8);
    type DescClean2 = unsafe extern "system" fn(u64);
    type QueueSpawn = unsafe extern "system" fn(*const Closure, *const Closure, *mut u8, *const [u64; 4]) -> i32;

    unsafe { game::<DescInit>(base, SPAWN_DESC_INIT)(desc.bytes.as_mut_ptr()) };
    desc.write_u16(0x730, 0x10);
    desc.write_u32(0x630, model_idx);
    // Normal script vehicle pop/ownership flags (from `FUN_144ab8920`), NOT cheat freeze flags.
    desc.write_u64(0x634, 0x0000_0007_0000_0005);
    // 4x4 transform matrix at +0x650 (Right, Forward, Up, Position).
    desc.write_f32(0x650, right_x);
    desc.write_f32(0x654, right_y);
    desc.write_f32(0x658, 0.0);
    desc.write_f32(0x65c, 0.0);
    desc.write_f32(0x660, fwd_x);
    desc.write_f32(0x664, fwd_y);
    desc.write_f32(0x668, 0.0);
    desc.write_f32(0x66c, 0.0);
    desc.write_f32(0x670, 0.0);
    desc.write_f32(0x674, 0.0);
    desc.write_f32(0x678, 1.0);
    desc.write_f32(0x67c, 0.0);
    desc.write_f32(0x680, spawn_x);
    desc.write_f32(0x684, spawn_y);
    desc.write_f32(0x688, spawn_z);
    desc.write_f32(0x68c, 0.0);
    desc.write_u8(0x691, 1);
    desc.write_u8(0x695, 1);
    desc.write_u8(0x696, 1);
    desc.write_u8(0x6c6, 1);
    desc.write_u8(0x6e0, 6);

    let warp_capture: u32 = u32::from(warp_in);
    let fail_capture: u32 = 0;
    let on_spawn = Closure {
        data: (&warp_capture as *const u32).cast(),
        invoke: on_vehicle_spawned as *const () as usize,
        manage: base + COPY_U32,
        finish: base + NOTHING,
    };
    let on_fail = Closure {
        data: (&fail_capture as *const u32).cast(),
        invoke: on_vehicle_spawn_failed as *const () as usize,
        manage: base + COPY_U32,
        finish: base + NOTHING,
    };
    let zero_extra = [0u64; 4];

    let req_id = unsafe { game::<QueueSpawn>(base, VEHFACTORY_QUEUE_SPAWN)(&on_spawn, &on_fail, desc.bytes.as_mut_ptr(), &zero_extra) };

    // Clean up descriptor & streaming request just like `CHEAT_SpawnVehicleByModelHash`.
    desc.write_u64(0x350, 0x16);
    unsafe { game::<DescClean1>(base, SPAWN_DESC_CLEANUP1)(desc.bytes.as_mut_ptr().add(0x280)) };
    desc.write_u64(0x158, 0x10);
    let sub_obj = u64::from_le_bytes(desc.bytes[0x130..0x138].try_into().unwrap_or_default());
    unsafe { game::<DescClean2>(base, SPAWN_DESC_CLEANUP2)(sub_obj) };
    unsafe { game::<ReleaseReq>(base, STREAMING_RELEASE_REQ)(stream_req.as_mut_ptr()) };

    if req_id == -1 {
        return Err("Vehicle factory refused the spawn request (try again in open space).".to_owned());
    }
    Ok(if warp_in {
        format!("Spawning vehicle on ground (z={spawn_z:.1}) and seating you inside...")
    } else {
        format!("Spawning vehicle on ground (z={spawn_z:.1}) in front of you...")
    })
}

fn flip_vehicle(base: usize) -> Result<String, String> {
    let vehicle = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
    if vehicle == 0 {
        return Err("You are not in a vehicle.".to_owned());
    }
    let vtable = peek(vehicle, 8).filter(|&v| v != 0).ok_or("Vehicle vtable unreadable.")? as usize;
    let set_matrix_fn = peek(vtable + 0x170, 8).filter(|&f| f != 0).ok_or("SetMatrix vtable slot missing.")? as usize;
    let raw_pos = read(vehicle + 0x70, 16).ok_or("Vehicle position unreadable.")?;

    let mut fwd_x = peek(vehicle + 0x50, 4).map_or(0.0, |v| f32::from_bits(v as u32));
    let mut fwd_y = peek(vehicle + 0x54, 4).map_or(1.0, |v| f32::from_bits(v as u32));
    let len = (fwd_x * fwd_x + fwd_y * fwd_y).sqrt();
    if len > 1e-4 {
        fwd_x /= len;
        fwd_y /= len;
    } else {
        fwd_x = 0.0;
        fwd_y = 1.0;
    }

    #[repr(C, align(16))]
    struct Mat4([u8; 64]);
    let mut m = Mat4([0u8; 64]);
    let put_f32 = |buf: &mut [u8], off: usize, v: f32| buf[off..off + 4].copy_from_slice(&v.to_le_bytes());
    // Col 0: Right
    put_f32(&mut m.0, 0x00, fwd_y);
    put_f32(&mut m.0, 0x04, -fwd_x);
    // Col 1: Forward
    put_f32(&mut m.0, 0x10, fwd_x);
    put_f32(&mut m.0, 0x14, fwd_y);
    // Col 2: Up
    put_f32(&mut m.0, 0x28, 1.0);
    // Col 3: Sector-packed position copied verbatim, with Z bumped +0.6 m
    m.0[0x30..0x40].copy_from_slice(&raw_pos);
    let cur_z = f32::from_le_bytes(raw_pos[8..12].try_into().unwrap_or_default());
    put_f32(&mut m.0, 0x38, cur_z + 0.6);

    type SetMatrix = unsafe extern "system" fn(usize, *const Mat4, u8, u8, u8);
    // SAFETY: same virtual call (`vtable[+0x170]`) as `CHEAT_PlaceSpawnedVehicleCallback`.
    unsafe { std::mem::transmute::<usize, SetMatrix>(set_matrix_fn)(vehicle, &m, 1, 1, 0) };
    // Ensure unfrozen.
    if let Some(flags) = peek(vehicle + ENTITY_FROZEN_BYTE, 1)
        && flags & 1 != 0
    {
        unsafe { std::ptr::write_volatile((vehicle + ENTITY_FROZEN_BYTE) as *mut u8, (flags as u8) & !1) };
    }
    Ok("Flipped vehicle upright.".to_owned())
}

fn delete_vehicle(base: usize) -> Result<String, String> {
    let mut vehicle = peek(base + PLAYER_VEHICLE, 8).unwrap_or(0) as usize;
    let mut label = "current vehicle";
    if vehicle == 0 {
        let last_id = LAST_SPAWNED_VEH_ID.load(Relaxed);
        if last_id != 0 {
            vehicle = unsafe { game::<EntityToComponent>(base, RESOLVE_ENTITY_ID)(last_id) };
            label = "last spawned vehicle";
        }
    }
    if vehicle == 0 {
        return Err("No current or last spawned vehicle to delete.".to_owned());
    }
    type DelEntity = unsafe extern "system" fn(usize, u8);
    unsafe { game::<DelEntity>(base, ENTITY_DELETE_DEFERRED)(vehicle, 0) };
    if label == "last spawned vehicle" {
        LAST_SPAWNED_VEH_ID.store(0, Relaxed);
    }
    Ok(format!("Deleted {label}."))
}

fn warp_into_last_vehicle(base: usize, ped: usize) -> Result<String, String> {
    let last_id = LAST_SPAWNED_VEH_ID.load(Relaxed);
    if last_id == 0 {
        return Err("No spawned vehicle recorded yet.".to_owned());
    }
    let vehicle = unsafe { game::<EntityToComponent>(base, RESOLVE_ENTITY_ID)(last_id) };
    if vehicle == 0 {
        LAST_SPAWNED_VEH_ID.store(0, Relaxed);
        return Err("Last spawned vehicle no longer exists.".to_owned());
    }
    type WarpSeat = unsafe extern "system" fn(usize, usize, u8, i32);
    unsafe { game::<WarpSeat>(base, WARP_PED_INTO_VEHICLE)(ped, vehicle, 0, 0) };
    Ok("Seated in last spawned vehicle.".to_owned())
}

// ---------------------------------------------------------------------------
// Live Clothing / Outfit Changer
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct ClothingItemId([u32; 3]);

fn current_ped_bucket(base: usize, ped: usize) -> Option<u8> {
    let model_info = peek(ped + 0x20, 8).filter(|&p| p != 0)? as usize;
    let model_hash = peek(model_info + 0x60, 8)?;
    type GetBucket = unsafe extern "system" fn(u64) -> u8;
    Some(unsafe { game::<GetBucket>(base, PED_CLOTHING_BUCKET)(model_hash) } & 1)
}

fn apply_clothing_id_now(base: usize, ped: usize, item_id: &ClothingItemId) -> bool {
    let zero_ok = [0u64; 4];
    let zero_fail = [0u64; 4];
    type EquipFn = unsafe extern "system" fn(usize, *const ClothingItemId, u8, usize, *const [u64; 4], *const [u64; 4]) -> u8;
    // SAFETY: verified `FUN_1419e4e60` (`param_3 = 1` equips immediately on ped).
    unsafe { game::<EquipFn>(base, CLOTHING_EQUIP)(ped, item_id, 1, 0, &zero_ok, &zero_fail) != 0 }
}

fn clothing_label_by_hash(hash: u32, is_outfit: bool) -> String {
    let cat = feed::clothing();
    let list = if is_outfit { &cat.outfits } else { &cat.items };
    list.iter()
        .find(|e| e.hash == hash)
        .or_else(|| cat.outfits.iter().chain(cat.items.iter()).find(|e| e.hash == hash))
        .map(|e| e.name.clone())
        .unwrap_or_else(|| format!("{hash:#010x}"))
}

extern "system" fn on_clothing_streamed(item_id_ptr: *const ClothingItemId) {
    let _ = std::panic::catch_unwind(|| {
        if item_id_ptr.is_null() {
            return;
        }
        let base = BASE.load(Relaxed);
        if base == 0 {
            return;
        }
        let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
        if ped == 0 {
            return;
        }
        let item_id = unsafe { *item_id_ptr };
        let label = clothing_label_by_hash(item_id.0[0], false);
        let ok = apply_clothing_id_now(base, ped, &item_id);
        let outcome = if ok { Outcome::Applied } else { Outcome::Refused };
        let msg = if ok {
            format!("Equipped {label} live on player.")
        } else {
            format!("Streamed {label}, but ped rejected equip (incompatible slot/character).")
        };
        feed::cheat_outcome(Cheat::EquipClothing { hash: item_id.0[0], is_outfit: false }, outcome, msg);
    });
}

extern "system" fn on_clothing_stream_failed(item_id_ptr: *const ClothingItemId) {
    let _ = std::panic::catch_unwind(|| {
        let hash = if item_id_ptr.is_null() { 0 } else { unsafe { (*item_id_ptr).0[0] } };
        let label = clothing_label_by_hash(hash, false);
        feed::cheat_outcome(
            Cheat::EquipClothing { hash, is_outfit: false },
            Outcome::Refused,
            format!("Could not stream clothing asset {label}."),
        );
    });
}

fn equip_clothing(base: usize, ped: usize, hash: u32, is_outfit: bool) -> Result<String, String> {
    if hash == 0 {
        return Err("Select an outfit or clothing item first.".to_owned());
    }
    let label = clothing_label_by_hash(hash, is_outfit);
    let bucket = current_ped_bucket(base, ped).ok_or("Could not determine current character clothing bucket.")?;
    let mut item_id = ClothingItemId([0; 3]);
    type BuildId = unsafe extern "system" fn(*mut ClothingItemId, u32, u32) -> *mut ClothingItemId;
    // SAFETY: `FUN_141a678a0` builds the 12-byte ClothingItemId for either an outfit or an item.
    unsafe { game::<BuildId>(base, CLOTHING_BUILD_ID)(&mut item_id, hash, u32::from(bucket)) };
    if item_id.0[0] == 0 {
        return Err(format!("{label} is not valid for this character."));
    }

    type IsLoaded = unsafe extern "system" fn(*const ClothingItemId) -> u8;
    let loaded = unsafe { game::<IsLoaded>(base, CLOTHING_IS_LOADED)(&item_id) } != 0;
    if loaded {
        if apply_clothing_id_now(base, ped, &item_id) {
            return Ok(format!("Equipped {label} live."));
        }
        return Err(format!("Game rejected {label} on this ped."));
    }

    // Stream asynchronously and apply immediately on completion.
    let on_ok = Closure {
        data: (&item_id as *const ClothingItemId).cast(),
        invoke: on_clothing_streamed as *const () as usize,
        manage: base + COPY_12_BYTES,
        finish: base + NOTHING,
    };
    let on_fail = Closure {
        data: (&item_id as *const ClothingItemId).cast(),
        invoke: on_clothing_stream_failed as *const () as usize,
        manage: base + COPY_12_BYTES,
        finish: base + NOTHING,
    };
    let mut out_id = ClothingItemId([0; 3]);
    let zero_ctx = [0u64; 2];
    type StreamAsync = unsafe extern "system" fn(*mut ClothingItemId, *const ClothingItemId, u32, *const [u64; 2], *const Closure, *const Closure);
    unsafe { game::<StreamAsync>(base, CLOTHING_STREAM_ASYNC)(&mut out_id, &item_id, 6, &zero_ctx, &on_ok, &on_fail) };
    if out_id.0[0] == 0 {
        return Err(format!("Game could not queue streaming for {label}."));
    }
    Ok(format!("Streaming & equipping {label}..."))
}

fn remove_clothing(base: usize, ped: usize, hash: u32, is_outfit: bool) -> Result<String, String> {
    if hash == 0 {
        return Err("Select an outfit or clothing item to remove.".to_owned());
    }
    let label = clothing_label_by_hash(hash, is_outfit);
    let ped_id = peek(ped + ENTITY_ID, 4).ok_or("Player ped id unreadable.")? as u32;
    if is_outfit {
        type RemoveOutfit = unsafe extern "system" fn(u32, u32);
        unsafe { game::<RemoveOutfit>(base, CLOTHING_REMOVE_OUTFIT)(ped_id, hash) };
        Ok(format!("Removed outfit {label}."))
    } else {
        type RemoveItem = unsafe extern "system" fn(u32, u32, u32);
        unsafe { game::<RemoveItem>(base, CLOTHING_REMOVE_ITEM)(ped_id, hash, 0) };
        Ok(format!("Removed {label}."))
    }
}

// ---------------------------------------------------------------------------
// Live Dynamic Catalog Discovery (Vehicles, Weathers, Wardrobe)
// ---------------------------------------------------------------------------

fn refresh_all_catalogs(base: usize, manual: bool) -> String {
    let veh_count = refresh_vehicle_catalog(base);
    let weather_count = refresh_weather_catalog(base);
    let (outfit_count, item_count) = refresh_clothing_catalog(base);
    if veh_count > FALLBACK_VEHICLES.len() && weather_count > 0 && (outfit_count > 0 || item_count > 0 || manual) {
        CATALOGS_LOADED.store(true, Relaxed);
        sync_ticking();
    }
    tracing::info!(veh_count, weather_count, outfit_count, item_count, "title cheats: refreshed live catalogs");
    format!("Loaded {veh_count} vehicles, {weather_count} weathers, {outfit_count} outfits, {item_count} clothing items.")
}

/// Resolves the RAGE `eVehicleClass` byte (`*(u8*)(CVehicleModelInfo + 0x3da) & 0x1f`,
/// verified in `FUN_144aac230` = `GET_VEHICLE_CLASS_FROM_NAME`) to a clean category name.
fn vehicle_class_by_id(base: usize, class_id: u8) -> String {
    // First ask the game's own GXT2 table (`VEH_CLASS_0`..`VEH_CLASS_22`).
    let key = format!("VEH_CLASS_{class_id}");
    if let Some(loc) = localized_string(base, joaat(&key)) {
        return loc;
    }
    const CLASS_NAMES: [&str; 23] = [
        "Compacts",
        "Sedans",
        "SUVs",
        "Coupes",
        "Muscle",
        "Sports Classics",
        "Sports",
        "Super",
        "Motorcycles",
        "Off-Road",
        "Industrial",
        "Utility",
        "Vans",
        "Cycles",
        "Boats",
        "Helicopters",
        "Planes",
        "Service",
        "Emergency",
        "Military",
        "Commercial",
        "Trains",
        "Open Wheel",
    ];
    CLASS_NAMES
        .get(usize::from(class_id))
        .map_or_else(|| "Other".to_owned(), |s| (*s).to_owned())
}

fn refresh_vehicle_catalog(base: usize) -> usize {
    let mut localized_out: Vec<VehicleEntry> = Vec::new();
    let mut fallback_out: Vec<VehicleEntry> = Vec::new();
    let store = peek(base + VEHMETA_STORE, 8).unwrap_or(0) as usize;
    let pool_base = peek(base + METADATA_POOL_BASE, 8).unwrap_or(0) as usize;
    let mut store_count = 0usize;
    let mut valid_entries = 0usize;
    let mut registered_entries = 0usize;
    let mut samples: Vec<String> = Vec::new();

    if store != 0 && pool_base != 0 {
        store_count = (peek(store + 0x14, 4).unwrap_or(0) as usize).min(8192);
        let offsets_ptr = peek(store + 0x18, 8).unwrap_or(0) as usize;
        if store_count > 0 && offsets_ptr != 0
            && let Some(raw_offsets) = read(offsets_ptr, store_count * 4)
        {
            type Lookup = unsafe extern "system" fn(u64, *mut u32, u8) -> usize;
            let mut seen = std::collections::HashSet::with_capacity(store_count);
            for chunk in raw_offsets.chunks_exact(4) {
                let off = u32::from_le_bytes(chunk.try_into().unwrap_or_default()) as usize;
                if off == 0 {
                    continue;
                }
                let entry = pool_base.wrapping_add(off);
                let Some(header) = read(entry, 0x48) else { continue };
                if header[0x19] != 1 {
                    continue;
                }
                valid_entries += 1;
                let model_hash = u64::from_le_bytes(header[0x20..0x28].try_into().unwrap_or_default());
                if model_hash == 0 || !seen.insert(model_hash) {
                    continue;
                }
                // Look up `CVehicleModelInfo*` in the live model hash table.
                let mut idx = NO_MODEL;
                let info = unsafe { game::<Lookup>(base, MODEL_LOOKUP)(model_hash, &mut idx, 0) };
                if (idx & NO_MODEL) == NO_MODEL || info == 0 {
                    continue;
                }
                registered_entries += 1;

                // Category/class directly from `CVehicleModelInfo + 0x3da` (`& 0x1f`,
                // verified in `FUN_144aac230`).
                let class_id = peek(info + 0x3da, 1).map_or(0xff, |b| (b as u8) & 0x1f);
                let class_name = vehicle_class_by_id(base, class_id);

                // Display name hash from `CVehicleModelInfo + 0x118` (verified in
                // `FUN_144ab2a70` / `FUN_144ab1440` / HUD `FUN_1456b6940`).
                let info_name_hash = peek(info + 0x118, 4).unwrap_or(0) as u32;
                let info_name = localized_string(base, info_name_hash);

                let meta = u64::from_le_bytes(header[0x10..0x18].try_into().unwrap_or_default()) as usize;
                let (meta_disp, meta_make, meta_b4) = if meta != 0 {
                    let h18 = peek(meta + 0x18, 4).unwrap_or(0) as u32;
                    let h1c = peek(meta + 0x1c, 4).unwrap_or(0) as u32;
                    let hb4 = peek(meta + 0xb4, 4).unwrap_or(0) as u32;
                    (
                        localized_string(base, h18),
                        localized_string(base, h1c),
                        localized_string(base, hb4),
                    )
                } else {
                    (None, None, None)
                };

                let name = info_name
                    .clone()
                    .or_else(|| meta_b4.clone())
                    .or(meta_disp)
                    .or_else(|| localized_string(base, model_hash as u32))
                    .unwrap_or_default();

                // Make / manufacturer: use `meta + 0x1c` if localized, else if `meta + 0xb4`
                // localized to something distinct from the display name (e.g. brand on HUD).
                let make = meta_make
                    .or_else(|| {
                        match (&info_name, &meta_b4) {
                            (Some(n), Some(b)) if !n.eq_ignore_ascii_case(b) && !b.eq_ignore_ascii_case(&class_name) => {
                                Some(b.clone())
                            }
                            _ => None,
                        }
                    })
                    .unwrap_or_default();

                if samples.len() < 5 {
                    samples.push(format!(
                        "{model_hash:#x}: name={name:?} make={make:?} cls_id={class_id}({class_name}) info118={info_name_hash:#x} b4={meta_b4:?}"
                    ));
                }

                if !name.is_empty() {
                    localized_out.push(VehicleEntry {
                        hash: model_hash,
                        name,
                        make,
                        class_name,
                    });
                } else {
                    let label = if !make.is_empty() {
                        format!("{make} ({model_hash:#010x})")
                    } else {
                        format!("Vehicle #{:03} ({model_hash:#010x})", fallback_out.len() + 1)
                    };
                    fallback_out.push(VehicleEntry {
                        hash: model_hash,
                        name: label,
                        make: String::new(),
                        class_name,
                    });
                }
            }
        }
    }

    tracing::info!(
        store = format_args!("{store:#x}"),
        pool_base = format_args!("{pool_base:#x}"),
        store_count,
        valid_entries,
        registered_entries,
        localized = localized_out.len(),
        fallback = fallback_out.len(),
        samples = %samples.join(" | "),
        "title cheats: vehicle metadata scan"
    );

    let mut out = if !localized_out.is_empty() {
        localized_out
    } else if !fallback_out.is_empty() {
        fallback_out
    } else {
        FALLBACK_VEHICLES
            .iter()
            .map(|&(hash, label)| VehicleEntry {
                hash,
                name: label.to_owned(),
                make: String::new(),
                class_name: "Cheat".to_owned(),
            })
            .collect()
    };

    if out.len() > FALLBACK_VEHICLES.len() {
        out.sort_by(|a, b| a.display_label().to_ascii_lowercase().cmp(&b.display_label().to_ascii_lowercase()));
    }
    let n = out.len();
    feed::publish_vehicles(out);
    n
}

fn refresh_weather_catalog(base: usize) -> usize {
    let count = (peek(base + WEATHER_COUNT, 4).unwrap_or(0) as usize).min(128);
    let table = peek(base + WEATHER_TABLE, 8).unwrap_or(0) as usize;
    let from = peek(base + WEATHER_FROM, 4).unwrap_or(0) as u32;
    let to = peek(base + WEATHER_TO, 4).unwrap_or(0) as u32;
    let locked = peek(base + WEATHER_LOCKED, 1).unwrap_or(0) != 0;
    let mut entries = Vec::with_capacity(count);
    if count > 0 && table != 0 {
        for i in 0..count {
            let hash = peek(table + i * 0x38, 4).unwrap_or(0) as u32;
            let name = weather_name_from_hash(base, hash, i as u32);
            entries.push(WeatherEntry {
                index: i as u32,
                hash,
                name,
            });
        }
    }
    let n = entries.len();
    feed::publish_weathers(entries, from, to, locked);
    n
}

/// Cached bulk snapshot of `CItemDatabase` (`DAT_14abb75a0`) tables used to resolve
/// localized clothing/outfit display names and item categories in O(1) memory reads.
struct ItemDbIndex {
    /// `item_hash -> (category_hash, group_hash)` from `item_db + 0x58` (stride `0x68`).
    item_cats: std::collections::HashMap<u32, (u32, u32)>,
    /// `bundle_hash -> ui_key` from `item_db + 0x70` (stride `0x20`).
    bundle_ui_keys: std::collections::HashMap<u32, u32>,
    /// `key -> (title_hash, groups_ptr, groups_count)` from `item_db + 0x110` (stride `0x30`).
    item_ui: std::collections::HashMap<u32, (u32, usize, u16)>,
    /// `ui_key -> (title_hash, groups_ptr, groups_count)` from `item_db + 0x128` (stride `0x30`).
    bundle_ui: std::collections::HashMap<u32, (u32, usize, u16)>,
}

impl ItemDbIndex {
    fn load(base: usize) -> Self {
        let mut idx = Self {
            item_cats: std::collections::HashMap::new(),
            bundle_ui_keys: std::collections::HashMap::new(),
            item_ui: std::collections::HashMap::new(),
            bundle_ui: std::collections::HashMap::new(),
        };
        let item_db = peek(base + ITEM_DATABASE, 8).unwrap_or(0) as usize;
        if item_db == 0 {
            return idx;
        }

        let u32_at = |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap_or_default());
        let u16_at = |b: &[u8], off: usize| u16::from_le_bytes(b[off..off + 2].try_into().unwrap_or_default());
        let u64_at = |b: &[u8], off: usize| u64::from_le_bytes(b[off..off + 8].try_into().unwrap_or_default());

        // 1. CItemInfo table (`+0x58` ptr, `+0x60` u16 count, stride `0x68`).
        let item_ptr = peek(item_db + 0x58, 8).unwrap_or(0) as usize;
        let item_count = (peek(item_db + 0x60, 2).unwrap_or(0) as usize).min(65535);
        if item_ptr != 0 && item_count > 0
            && let Some(raw) = read(item_ptr, item_count * 0x68)
        {
            idx.item_cats.reserve(item_count);
            for e in raw.chunks_exact(0x68) {
                let key = u32_at(e, 0x00);
                if key != 0 {
                    idx.item_cats.insert(key, (u32_at(e, 0x14), u32_at(e, 0x18)));
                }
            }
        }

        // 2. Bundle -> UI key mapping (`+0x70` ptr, `+0x78` u16 count, stride `0x20`).
        let bundle_ptr = peek(item_db + 0x70, 8).unwrap_or(0) as usize;
        let bundle_count = (peek(item_db + 0x78, 2).unwrap_or(0) as usize).min(65535);
        if bundle_ptr != 0 && bundle_count > 0
            && let Some(raw) = read(bundle_ptr, bundle_count * 0x20)
        {
            idx.bundle_ui_keys.reserve(bundle_count);
            for e in raw.chunks_exact(0x20) {
                let key = u32_at(e, 0x00);
                let ui_key = u32_at(e, 0x08);
                if key != 0 && ui_key != 0 {
                    idx.bundle_ui_keys.insert(key, ui_key);
                }
            }
        }

        // 3. Item UI Data (`+0x110` ptr, `+0x118` u16 count, stride `0x30`).
        let ui_ptr = peek(item_db + 0x110, 8).unwrap_or(0) as usize;
        let ui_count = (peek(item_db + 0x118, 2).unwrap_or(0) as usize).min(65535);
        if ui_ptr != 0 && ui_count > 0
            && let Some(raw) = read(ui_ptr, ui_count * 0x30)
        {
            idx.item_ui.reserve(ui_count);
            for e in raw.chunks_exact(0x30) {
                let key = u32_at(e, 0x00);
                if key != 0 {
                    idx.item_ui.insert(key, (u32_at(e, 0x08), u64_at(e, 0x10) as usize, u16_at(e, 0x18)));
                }
            }
        }

        // 4. Bundle/Group UI Data (`+0x128` ptr, `+0x130` u16 count, stride `0x30`).
        let bui_ptr = peek(item_db + 0x128, 8).unwrap_or(0) as usize;
        let bui_count = (peek(item_db + 0x130, 2).unwrap_or(0) as usize).min(65535);
        if bui_ptr != 0 && bui_count > 0
            && let Some(raw) = read(bui_ptr, bui_count * 0x30)
        {
            idx.bundle_ui.reserve(bui_count);
            for e in raw.chunks_exact(0x30) {
                let key = u32_at(e, 0x00);
                if key != 0 {
                    idx.bundle_ui.insert(key, (u32_at(e, 0x08), u64_at(e, 0x10) as usize, u16_at(e, 0x18)));
                }
            }
        }

        idx
    }

    fn resolve_ui_entry(&self, base: usize, entry: (u32, usize, u16)) -> Option<String> {
        let (title_hash, groups_ptr, groups_count) = entry;
        let mut preferred_hash = 0u32;
        let mut standard_hash = 0u32;
        let mut other_hashes: Vec<u32> = Vec::new();

        let count = usize::from(groups_count).min(32);
        if groups_ptr != 0 && count > 0
            && let Some(raw) = read(groups_ptr, count * 0x18)
        {
            for g in raw.chunks_exact(0x18) {
                let label_type = u32::from_le_bytes(g[0x00..0x04].try_into().unwrap_or_default());
                let hashes_ptr = u64::from_le_bytes(g[0x08..0x10].try_into().unwrap_or_default()) as usize;
                let hash_count = u16::from_le_bytes(g[0x10..0x12].try_into().unwrap_or_default());
                if hashes_ptr == 0 || hash_count == 0 {
                    continue;
                }
                let Some(first_hash) = peek(hashes_ptr, 4).map(|v| v as u32).filter(|&h| h != 0) else {
                    continue;
                };
                if label_type == ITEMDB_LABEL_PREFERRED_NAME {
                    preferred_hash = first_hash;
                    break;
                } else if label_type == ITEMDB_LABEL_NAME && standard_hash == 0 {
                    standard_hash = first_hash;
                } else {
                    other_hashes.push(first_hash);
                }
            }
        }

        // Exact priority verified in `FUN_14369dd00` & `FUN_141a87d70`:
        // 1. Preferred UI name (`0x00dca6e6`)
        // 2. Standard item name (`0x73186832`)
        // 3. Entry's primary title hash (`entry + 0x08`)
        // 4. Any short localized label in remaining groups (avoiding long descriptions).
        for h in [preferred_hash, standard_hash, title_hash] {
            if let Some(s) = localized_string(base, h) {
                return Some(s);
            }
        }
        other_hashes
            .into_iter()
            .filter_map(|h| localized_string(base, h))
            .min_by_key(|s| s.len())
            .filter(|s| s.len() <= 72)
    }

    fn display_name(&self, base: usize, key: u32) -> Option<String> {
        if key == 0 {
            return None;
        }
        if let Some(&entry) = self.item_ui.get(&key)
            && let Some(name) = self.resolve_ui_entry(base, entry)
        {
            return Some(name);
        }
        if let Some(&ui_key) = self.bundle_ui_keys.get(&key)
            && let Some(&entry) = self.bundle_ui.get(&ui_key)
            && let Some(name) = self.resolve_ui_entry(base, entry)
        {
            return Some(name);
        }
        if let Some(&entry) = self.bundle_ui.get(&key)
            && let Some(name) = self.resolve_ui_entry(base, entry)
        {
            return Some(name);
        }
        None
    }
}

/// Walks the game's live `WARDROBE_CATALOG_DB` (`DAT_14abb8e50`, verified in `FUN_142772770` &
/// `FUN_143e9b500`) to map item hashes to their real localized shop/wardrobe categories and
/// identify male-only vs female-only wardrobe entries.
struct WardrobeCatalogMap {
    root_count: usize,
    item_categories: std::collections::HashMap<u32, String>,
    male_items: std::collections::HashSet<u32>,
    female_items: std::collections::HashSet<u32>,
}

impl WardrobeCatalogMap {
    fn load(base: usize, item_db: &ItemDbIndex, is_female: Option<bool>) -> Self {
        let mut map = Self {
            root_count: 0,
            item_categories: std::collections::HashMap::new(),
            male_items: std::collections::HashSet::new(),
            female_items: std::collections::HashSet::new(),
        };
        let cat_db = peek(base + WARDROBE_CATALOG_DB, 8).unwrap_or(0) as usize;
        if cat_db == 0 {
            return map;
        }
        let roots_ptr = peek(cat_db + 0x10, 8).unwrap_or(0) as usize;
        let roots_count = (peek(cat_db + 0x18, 2).unwrap_or(0) as usize).min(2048);
        if roots_ptr == 0 || roots_count == 0 {
            return map;
        }
        let Some(raw_roots) = read(roots_ptr, roots_count * 0x28) else { return map };
        map.root_count = roots_count;

        let u32_at = |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap_or_default());
        let u16_at = |b: &[u8], off: usize| u16::from_le_bytes(b[off..off + 2].try_into().unwrap_or_default());
        let u64_at = |b: &[u8], off: usize| u64::from_le_bytes(b[off..off + 8].try_into().unwrap_or_default());

        // Order roots so the active character's wardrobe root is visited first.
        let primary_root = match is_female {
            Some(true) => CATALOG_ROOT_FEMALE,
            Some(false) => CATALOG_ROOT_MALE,
            None => 0,
        };
        let mut order: Vec<usize> = (0..roots_count).collect();
        order.sort_by_key(|&i| {
            let k = u32_at(&raw_roots[i * 0x28..], 0x00);
            if k == primary_root {
                0u8
            } else if k == CATALOG_ROOT_MALE || k == CATALOG_ROOT_FEMALE {
                1u8
            } else {
                2u8
            }
        });

        let mut visited_nodes = std::collections::HashSet::new();
        for i in order {
            let r = &raw_roots[i * 0x28..(i + 1) * 0x28];
            let root_key = u32_at(r, 0x00);
            let children_ptr = u64_at(r, 0x08) as usize;
            let children_count = usize::from(u16_at(r, 0x10)).min(512);
            let items_ptr = u64_at(r, 0x18) as usize;
            let items_count = usize::from(u16_at(r, 0x20)).min(4096);
            let root_label = resolve_category_hash(base, item_db, root_key);

            Self::record_items(
                items_ptr,
                items_count,
                root_key,
                root_label.as_deref(),
                &mut map.item_categories,
                &mut map.male_items,
                &mut map.female_items,
            );
            if children_ptr != 0 && children_count > 0
                && let Some(raw_children) = read(children_ptr, children_count * 8)
            {
                for chunk in raw_children.chunks_exact(8) {
                    let node_ptr = u64::from_le_bytes(chunk.try_into().unwrap_or_default()) as usize;
                    Self::walk_node(
                        base,
                        item_db,
                        node_ptr,
                        root_key,
                        root_label.as_deref(),
                        0,
                        &mut visited_nodes,
                        &mut map.item_categories,
                        &mut map.male_items,
                        &mut map.female_items,
                    );
                }
            }
        }
        map
    }

    fn record_items(
        items_ptr: usize,
        items_count: usize,
        root_key: u32,
        category: Option<&str>,
        item_categories: &mut std::collections::HashMap<u32, String>,
        male_items: &mut std::collections::HashSet<u32>,
        female_items: &mut std::collections::HashSet<u32>,
    ) {
        if items_ptr == 0 || items_count == 0 {
            return;
        }
        let Some(raw) = read(items_ptr, items_count * 0x18) else { return };
        for chunk in raw.chunks_exact(0x18) {
            let item_hash = u32::from_le_bytes(chunk[0..4].try_into().unwrap_or_default());
            if item_hash == 0 {
                continue;
            }
            if root_key == CATALOG_ROOT_MALE {
                male_items.insert(item_hash);
            } else if root_key == CATALOG_ROOT_FEMALE {
                female_items.insert(item_hash);
            }
            if let Some(cat) = category {
                item_categories.entry(item_hash).or_insert_with(|| cat.to_owned());
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_node(
        base: usize,
        item_db: &ItemDbIndex,
        node_ptr: usize,
        root_key: u32,
        parent_label: Option<&str>,
        depth: usize,
        visited: &mut std::collections::HashSet<usize>,
        item_categories: &mut std::collections::HashMap<u32, String>,
        male_items: &mut std::collections::HashSet<u32>,
        female_items: &mut std::collections::HashSet<u32>,
    ) {
        if node_ptr == 0 || depth > 8 || !visited.insert(node_ptr) {
            return;
        }
        let Some(hdr) = read(node_ptr, 0x34) else { return };
        let u32_at = |off: usize| u32::from_le_bytes(hdr[off..off + 4].try_into().unwrap_or_default());
        let u16_at = |off: usize| u16::from_le_bytes(hdr[off..off + 2].try_into().unwrap_or_default());
        let u64_at = |off: usize| u64::from_le_bytes(hdr[off..off + 8].try_into().unwrap_or_default());

        let node_key = u32_at(0x00);
        let label_a = u32_at(0x04);
        let label_b = u32_at(0x08);
        let label_c = u32_at(0x0c);

        // Prefer localized category title for this node; fall back to parent category label.
        let own_label = resolve_category_hash(base, item_db, node_key)
            .or_else(|| localized_string(base, label_a))
            .or_else(|| localized_string(base, label_b))
            .or_else(|| localized_string(base, label_c));
        let eff_label = own_label.as_deref().or(parent_label);

        let items_ptr = u64_at(0x28) as usize;
        let items_count = usize::from(u16_at(0x30)).min(4096);
        Self::record_items(items_ptr, items_count, root_key, eff_label, item_categories, male_items, female_items);

        let sub_ptr = u64_at(0x18) as usize;
        let sub_count = usize::from(u16_at(0x20)).min(512);
        if sub_ptr != 0 && sub_count > 0
            && let Some(raw_sub) = read(sub_ptr, sub_count * 8)
        {
            for chunk in raw_sub.chunks_exact(8) {
                let child = u64::from_le_bytes(chunk.try_into().unwrap_or_default()) as usize;
                Self::walk_node(
                    base,
                    item_db,
                    child,
                    root_key,
                    eff_label,
                    depth + 1,
                    visited,
                    item_categories,
                    male_items,
                    female_items,
                );
            }
        }
    }
}

fn resolve_category_hash(base: usize, item_db: &ItemDbIndex, hash: u32) -> Option<String> {
    if hash == 0 {
        return None;
    }
    item_db
        .display_name(base, hash)
        .or_else(|| localized_string(base, hash))
        .or_else(|| known_clothing_category_label(hash).map(str::to_owned))
}

fn current_ped_is_female(base: usize, ped: usize) -> Option<bool> {
    let ped_id = peek(ped + ENTITY_ID, 4)? as u32;
    type GetComp12 = unsafe extern "system" fn(u32) -> usize;
    // SAFETY: verified `ECS_GetComponentSlot12` (`0x144e59150`); bit 3 of `+0x2b` is female flag
    // (verified in `FUN_142772770` & `FUN_142f7fc30`).
    let comp = unsafe { game::<GetComp12>(base, PED_GENDER_COMPONENT)(ped_id) };
    if comp == 0 {
        return None;
    }
    peek(comp + 0x2b, 1).map(|b| (b & 8) != 0)
}

/// Appends `(2)`, `(3)`, ... only when multiple entries share the exact same `(category, name)`.
fn disambiguate_clothing_names(entries: &mut [ClothingEntry]) {
    let mut totals: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
    for e in entries.iter() {
        *totals.entry((e.category.to_ascii_lowercase(), e.name.to_ascii_lowercase())).or_insert(0) += 1;
    }
    let mut seen: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
    for e in entries.iter_mut() {
        let key = (e.category.to_ascii_lowercase(), e.name.to_ascii_lowercase());
        if totals.get(&key).copied().unwrap_or(0) > 1 {
            let n = seen.entry(key).or_insert(0);
            *n += 1;
            if *n > 1 {
                e.name = format!("{} ({n})", e.name);
            }
        }
    }
}

fn refresh_clothing_catalog(base: usize) -> (usize, usize) {
    let ped = peek(base + PLAYER_PED, 8).unwrap_or(0) as usize;
    if ped == 0 {
        return (0, 0);
    }
    let model_hash = peek(ped + 0x20, 8)
        .filter(|&mi| mi != 0)
        .and_then(|mi| peek(mi as usize + 0x60, 8))
        .unwrap_or(0);
    let Some(bucket) = current_ped_bucket(base, ped) else { return (0, 0) };
    let is_female = current_ped_is_female(base, ped);
    LAST_PED_MODEL_HASH.store(model_hash, Relaxed);

    let item_db = ItemDbIndex::load(base);
    let catalog = WardrobeCatalogMap::load(base, &item_db, is_female);

    let filter_opposite_gender = |hash: u32| -> bool {
        match is_female {
            Some(false) => !catalog.male_items.is_empty() && catalog.female_items.contains(&hash) && !catalog.male_items.contains(&hash),
            Some(true) => !catalog.female_items.is_empty() && catalog.male_items.contains(&hash) && !catalog.female_items.contains(&hash),
            None => false,
        }
    };

    // 1. Outfits (`OUTFIT_STORE[bucket]`, stride `0x50`).
    let mut localized_outfits = Vec::new();
    let mut fallback_outfits = Vec::new();
    let mut outfit_samples: Vec<String> = Vec::new();
    let mut total_outfits = 0usize;
    let outfit_root = peek(base + OUTFIT_STORE, 8).unwrap_or(0) as usize;
    if outfit_root != 0 {
        let store = outfit_root + usize::from(bucket) * 0x30;
        let count = (peek(store + 0x0c, 4).unwrap_or(0) as usize).min(32768);
        let arr = peek(store + 0x10, 8).unwrap_or(0) as usize;
        if count > 0 && arr != 0
            && let Some(raw) = read(arr, count * 0x50)
        {
            total_outfits = count;
            let mut seen = std::collections::HashSet::with_capacity(count);
            for chunk in raw.chunks_exact(0x50) {
                let hash = u32::from_le_bytes(chunk[0..4].try_into().unwrap_or_default());
                if hash == 0 || !seen.insert(hash) || filter_opposite_gender(hash) {
                    continue;
                }
                let loc_name = item_db.display_name(base, hash).or_else(|| localized_string(base, hash));
                let category = catalog
                    .item_categories
                    .get(&hash)
                    .cloned()
                    .unwrap_or_else(|| "Outfits".to_owned());
                if let Some(name) = loc_name {
                    if outfit_samples.len() < 5 {
                        outfit_samples.push(format!("{hash:#010x}={name:?}[{category}]"));
                    }
                    localized_outfits.push(ClothingEntry {
                        hash,
                        name,
                        category,
                        category_hash: 0,
                        is_outfit: true,
                    });
                } else if fallback_outfits.len() < 2048 {
                    fallback_outfits.push(ClothingEntry {
                        hash,
                        name: format!("Outfit #{:03} ({hash:#010x})", fallback_outfits.len() + 1),
                        category,
                        category_hash: 0,
                        is_outfit: true,
                    });
                }
            }
        }
    }

    // 2. Individual Clothing Items (`CLOTHING_STORE[bucket]`, stride `0x58`).
    let mut localized_items = Vec::new();
    let mut fallback_items = Vec::new();
    let mut item_samples: Vec<String> = Vec::new();
    let mut total_items = 0usize;
    let item_root = peek(base + CLOTHING_STORE, 8).unwrap_or(0) as usize;
    if item_root != 0 {
        let store = item_root + usize::from(bucket) * 0x30;
        let count = (peek(store + 0x0c, 4).unwrap_or(0) as usize).min(65536);
        let arr = peek(store + 0x10, 8).unwrap_or(0) as usize;
        if count > 0 && arr != 0
            && let Some(raw) = read(arr, count * 0x58)
        {
            total_items = count;
            // First pass: index `hash -> (parent_hash, raw_cat_hash)` so we can walk up
            // `parent_hash` whenever `entry + 0x18 == 0` (matching `FUN_143e4ada0`).
            let mut hierarchy: std::collections::HashMap<u32, (u32, u32)> = std::collections::HashMap::with_capacity(count);
            let mut ordered_hashes: Vec<u32> = Vec::with_capacity(count);
            for chunk in raw.chunks_exact(0x58) {
                let hash = u32::from_le_bytes(chunk[0x00..0x04].try_into().unwrap_or_default());
                if hash == 0 {
                    continue;
                }
                let parent = u32::from_le_bytes(chunk[0x04..0x08].try_into().unwrap_or_default());
                let raw_cat = u32::from_le_bytes(chunk[0x18..0x1c].try_into().unwrap_or_default());
                if hierarchy.insert(hash, (parent, raw_cat)).is_none() {
                    ordered_hashes.push(hash);
                }
            }

            let resolve_inherited_cat = |start: u32| -> u32 {
                let mut cur = start;
                for _ in 0..16 {
                    let Some(&(parent, cat)) = hierarchy.get(&cur) else { break };
                    if cat != 0 {
                        return cat;
                    }
                    if parent == 0 || parent == cur {
                        break;
                    }
                    cur = parent;
                }
                0
            };

            for hash in ordered_hashes {
                if filter_opposite_gender(hash) {
                    continue;
                }
                let inherited_cat = resolve_inherited_cat(hash);
                let (item_info_cat, item_info_group) = item_db.item_cats.get(&hash).copied().unwrap_or((0, 0));

                // Category priority:
                // 1. Live Wardrobe / Shop Catalog tree (`WARDROBE_CATALOG_DB`)
                // 2. Inherited `CLOTHING_STORE` category hash (`FUN_143e4ada0`) via UI Data / GXT2 / table
                // 3. `CItemInfo` category & group hashes (`item_db + 0x58`) via UI Data / GXT2 / table
                let category = catalog
                    .item_categories
                    .get(&hash)
                    .cloned()
                    .or_else(|| resolve_category_hash(base, &item_db, inherited_cat))
                    .or_else(|| resolve_category_hash(base, &item_db, item_info_cat))
                    .or_else(|| resolve_category_hash(base, &item_db, item_info_group))
                    .unwrap_or_else(|| {
                        if inherited_cat != 0 {
                            format!("Slot {inherited_cat:#010x}")
                        } else {
                            "Other".to_owned()
                        }
                    });

                let loc_name = item_db.display_name(base, hash).or_else(|| localized_string(base, hash));
                if let Some(name) = loc_name {
                    if item_samples.len() < 5 {
                        item_samples.push(format!(
                            "{hash:#010x}={name:?}[{category}] (cat={inherited_cat:#x} icat={item_info_cat:#x})"
                        ));
                    }
                    localized_items.push(ClothingEntry {
                        hash,
                        name,
                        category,
                        category_hash: inherited_cat,
                        is_outfit: false,
                    });
                } else if fallback_items.len() < 4000 {
                    fallback_items.push(ClothingEntry {
                        hash,
                        name: format!("{category} #{:03} ({hash:#010x})", fallback_items.len() + 1),
                        category,
                        category_hash: inherited_cat,
                        is_outfit: false,
                    });
                }
            }
        }
    }

    tracing::info!(
        bucket,
        ?is_female,
        item_db_items = item_db.item_cats.len(),
        item_db_ui = item_db.item_ui.len(),
        item_db_bundle_ui = item_db.bundle_ui.len(),
        catalog_roots = catalog.root_count,
        catalog_mapped = catalog.item_categories.len(),
        catalog_male = catalog.male_items.len(),
        catalog_female = catalog.female_items.len(),
        total_outfits,
        localized_outfits = localized_outfits.len(),
        total_items,
        localized_items = localized_items.len(),
        outfit_samples = %outfit_samples.join(" | "),
        item_samples = %item_samples.join(" | "),
        "title cheats: clothing metadata scan"
    );

    let mut outfits = if !localized_outfits.is_empty() { localized_outfits } else { fallback_outfits };
    let mut items = if !localized_items.is_empty() { localized_items } else { fallback_items };

    outfits.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()).then_with(|| a.hash.cmp(&b.hash)));
    items.sort_by(|a, b| {
        a.category
            .to_ascii_lowercase()
            .cmp(&b.category.to_ascii_lowercase())
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.hash.cmp(&b.hash))
    });
    disambiguate_clothing_names(&mut outfits);
    disambiguate_clothing_names(&mut items);

    let cat_set: std::collections::BTreeSet<String> = items.iter().map(|e| e.category.clone()).collect();
    let categories: Vec<String> = cat_set.into_iter().collect();
    let o_len = outfits.len();
    let i_len = items.len();
    let character_label = match (bucket, is_female) {
        (0, Some(false)) => "Jason".to_owned(),
        (0, Some(true)) => "Lucia".to_owned(),
        _ => format!("Character Slot {}", bucket + 1),
    };
    feed::publish_clothing(ClothingCatalog {
        bucket,
        character_label,
        outfits,
        items,
        categories,
    });
    (o_len, i_len)
}

// ---------------------------------------------------------------------------
// Cash Reward Path
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CashPackage {
    id: u32,
    amount: i64,
    area: u32,
}

fn cash_packages(base: usize) -> Vec<CashPackage> {
    let Some(table) = peek(base + REWARD_PACKAGES, 8).filter(|t| *t != 0) else { return Vec::new() };
    let table = table as usize;
    let (Some(entries), Some(count)) = (peek(table + 0x18, 8), peek(table + 0x20, 2)) else { return Vec::new() };
    let Some(all) = read(entries as usize, count as usize * 0x70) else { return Vec::new() };
    let u16_at = |b: &[u8], at: usize| u16::from_le_bytes([b[at], b[at + 1]]);
    let mut out = Vec::new();
    for entry in all.chunks_exact(0x70) {
        let id = u32::from_le_bytes(entry[..4].try_into().unwrap_or_default());
        let package = &entry[8..];
        if u16_at(package, 0x20) != 1 || u16_at(package, 0x30) != 0 || u16_at(package, 0x40) != 0 || u16_at(package, 0x50) != 0 {
            continue;
        }
        let outputs = u64::from_le_bytes(package[0x18..0x20].try_into().unwrap_or_default()) as usize;
        let Some(output) = (outputs != 0).then(|| read(outputs, 0x30)).flatten() else { continue };
        let word = |at: usize| u32::from_le_bytes(output[at..at + 4].try_into().unwrap_or_default());
        let amount = word(8) as i32;
        if word(0) == CASH_ITEM && amount > 0 && word(0xc) == 0 && word(0x14) == 0 {
            out.push(CashPackage { id, amount: i64::from(amount), area: word(4) });
        }
    }
    out
}

fn pick_cash_package(packages: &[CashPackage]) -> Option<(CashPackage, i64)> {
    let best = packages
        .iter()
        .filter(|p| p.amount <= CASH_TARGET)
        .max_by_key(|p| (p.amount, std::cmp::Reverse(p.id)))
        .or_else(|| packages.iter().min_by_key(|p| (p.amount, p.id)))?;
    let times = ((CASH_TARGET + best.amount - 1) / best.amount).clamp(1, CASH_MAX_GRANTS);
    Some((*best, times))
}

fn dollars(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}${out}", if n < 0 { "-" } else { "" })
}

#[repr(C)]
struct RewardRequest {
    vtable: usize,
    zero: u64,
    reason: u32,
    flag: u8,
    pad: [u8; 3],
    package: u32,
    rest: [u32; 9],
}

fn add_cash(base: usize) -> Result<String, String> {
    type Inventory = unsafe extern "system" fn() -> usize;
    type InventoryId = unsafe extern "system" fn(usize) -> u32;
    type CashIn = unsafe extern "system" fn(u32, u32) -> i64;
    type Grant = unsafe extern "system" fn(usize, *mut u32, *const RewardRequest, *mut u8);
    let inventory = unsafe { game::<Inventory>(base, PLAYER_INVENTORY)() };
    if inventory == 0 {
        return Err("The player has no inventory yet.".to_owned());
    }
    let id_fn = peek(inventory, 8).and_then(|vtable| peek(vtable as usize + 8, 8)).filter(|f| *f != 0).ok_or("Inventory unreadable.")?;
    let inventory_id = unsafe { std::mem::transmute::<usize, InventoryId>(id_fn as usize)(inventory) };
    let Some((package, times)) = pick_cash_package(&cash_packages(base)) else {
        return Err("No cash-only reward package available right now.".to_owned());
    };
    let mut areas = CASH_AREAS.to_vec();
    if package.area != 0 && !areas.contains(&package.area) {
        areas.push(package.area);
    }
    let cash = || areas.iter().map(|area| unsafe { game::<CashIn>(base, CASH_IN)(inventory_id, *area) }).sum::<i64>();
    let before = cash();
    let refused_id = peek(base + NO_TRANSACTION, 4).map(|v| v as u32);
    let request = RewardRequest {
        vtable: base + REWARD_REQUEST,
        zero: 0,
        reason: REWARD_REASON,
        flag: 0,
        pad: [0; 3],
        package: package.id,
        rest: [0; 9],
    };
    let mut taken = 0;
    for _ in 0..times {
        let mut transaction = 0u32;
        let mut flags = 0u8;
        unsafe { game::<Grant>(base, GRANT_REWARD)(inventory, &mut transaction, &request, &mut flags) };
        if Some(transaction) != refused_id {
            taken += 1;
        }
    }
    let after = cash();
    match (taken, after - before) {
        (0, _) => Err(format!("The game refused the cash grant (cash stays {}).", dollars(before))),
        (_, 0) => Ok(format!("Granted {taken}x {} (updates next tick).", dollars(package.amount))),
        (_, gained) => Ok(format!("Cash {} -> {} (+{}).", dollars(before), dollars(after), dollars(gained))),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_spawn_options_are_read_from_lines_and_bad_values_are_ignored() {
        let o = super::SwapOptions::parse("mode=pos
foot=0 # any
flags=drop
ahead=6.5
model=1
old=1
marker=1
req=8:22, 0x9:0,zz,0x200:1
mode=nonsense
ahead=900
model=7");
        assert_eq!((o.mode.as_str(), o.foot, o.keep_flags, o.ahead, o.model, o.old), ("pos", false, false, 6.5, 1, true));
        assert!(o.marker && !super::SwapOptions::parse("").marker);
        assert_eq!(o.req, [(8, 22), (9, 0)]);
        let d = super::SwapOptions::parse("");
        assert!(d.foot && d.keep_flags && d.ahead == 4.0 && !d.old);
        assert!(d.types.is_empty() && d.task.starts_with("none,0,3"));
    }

    use super::*;
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualFree};

    #[test]
    fn the_checks_are_bytes() {
        for c in &CHECKS {
            assert!(!c.hex.is_empty() && c.hex.len() % 2 == 0, "{}", c.what);
            assert_eq!(bytes(c.hex).len() * 2, c.hex.len(), "{}", c.what);
        }
        for cheat in Cheat::ALL {
            for n in ALWAYS.iter().chain(needs(cheat)) {
                assert!(CHECKS.iter().any(|c| c.what == *n), "{n}");
            }
        }
        let target = |at: usize, disp_at: usize, next: usize| {
            let b = bytes(CHECKS.iter().find(|c| c.at == at).unwrap().hex);
            let disp = i32::from_le_bytes(b[disp_at..disp_at + 4].try_into().unwrap());
            (at + next).wrapping_add_signed(disp as isize)
        };
        assert_eq!(target(0x301_19a0, 7, 11), PLAYER_PED);
        assert_eq!(target(0x301_19e0, 10, 14), PLAYER_PED);
        assert_eq!(target(0x301_1a91, 3, 7), PLAYER_VEHICLE);
        assert_eq!(target(RUN_IN_PHASE, 0xe, 0x12), 0x6e0_8b2c);
        assert_eq!(target(NEXT_WEATHER, 0xe9, 0xed), WEATHER_FROM);
        assert_eq!(target(NEXT_WEATHER, 0xf8, 0xfc), WEATHER_TO);
        // Immediate weather setter globals
        assert_eq!(target(WEATHER_SET_IMMEDIATE, 8, 12), WEATHER_COUNT);
        assert_eq!(target(WEATHER_SET_IMMEDIATE, 61, 65), WEATHER_FROM);
        assert_eq!(target(WEATHER_SET_IMMEDIATE, 67, 71), WEATHER_TO);
        assert_eq!(target(WEATHER_SET_IMMEDIATE, 89, 93), WEATHER_LOCKED);
        // Weather table lookup globals
        assert_eq!(target(WEATHER_FIND_BY_HASH, 42, 46), WEATHER_COUNT);
        assert_eq!(target(WEATHER_FIND_BY_HASH, 59, 63), WEATHER_TABLE);
        // Clock & pause global
        assert_eq!(target(ADVANCE_CLOCK, 0x29, 0x2d), CLOCK_TIME);
        assert_eq!(target(CLOCK_UPDATE, 0x9c, 0xa1), CLOCK_PAUSED);
        // Vehicle metadata store & pool base
        assert_eq!(target(VEHMETA_CHECK_SPAWNABLE, 4, 8), VEHMETA_STORE);
        assert_eq!(target(VEHMETA_CHECK_SPAWNABLE, 61, 65), METADATA_POOL_BASE);
        // Outfit, clothing, ItemDatabase & Wardrobe Catalog stores
        assert_eq!(target(OUTFIT_STORE_GET, 13, 17), OUTFIT_STORE);
        assert_eq!(target(CLOTHING_STORE_GET, 26, 30), CLOTHING_STORE);
        assert_eq!(target(ITEMDB_UI_LOOKUP, 0x2e, 0x32), ITEM_DATABASE);
        assert_eq!(target(CATALOG_GET_CATEGORIES, 0x13, 0x17), WARDROBE_CATALOG_DB);
        // Spawner pool & player
        assert_eq!(target(SPAWN_VEHICLE_CHEAT, 0x62, 0x66), SPAWN_POOL);
        assert_eq!(target(SPAWN_VEHICLE_CHEAT, 0x99, 0x9d), PLAYER_PED);
        // Inventory & rewards
        assert_eq!(target(PLAYER_INVENTORY, 3, 7), PLAYER_PED);
        assert_eq!(target(GRANT_REWARD, 0x53, 0x57), NO_TRANSACTION);
        assert_eq!(target(0x1bd_fab0, 0x3c, 0x40), REWARD_REQUEST);
        assert_eq!(target(0x332_fe45, 0xf, 0x13), REWARD_REQUEST);
        assert_eq!(target(0x332_fe45, 3, 7), REWARD_PACKAGES);
        assert_eq!(target(0x1ce_8d10, 0x6d, 0x71), REWARD_PACKAGES);
        assert_eq!(std::mem::size_of::<RewardRequest>(), 0x40);
        assert_eq!(std::mem::offset_of!(RewardRequest, package), 0x18);
        assert_eq!(std::mem::size_of::<ClothingItemId>(), 12);
        assert_eq!(std::mem::size_of::<VehicleSpawnDesc>(), 0x740);
    }

    #[test]
    fn joaat_matches_known_rage_hashes() {
        // Known RAGE case-insensitive JOAAT32 vectors.
        assert_eq!(joaat("EXTRASUNNY"), joaat("extrasunny"));
        assert_eq!(joaat("CLEAR"), 0x36a83d84);
        assert_eq!(joaat("RAIN"), 0x54a69840);
        assert_eq!(joaat("THUNDER"), 0xb677829f);
        assert_eq!(joaat("OVERCAST"), 0xbb898d2d);
    }

    #[test]
    fn gxt_cleaning_and_disambiguation() {
        assert_eq!(clean_gxt_text("~w~Vice ~h~Shirt~s~"), Some("Vice Shirt".to_owned()));
        assert_eq!(clean_gxt_text("Line1~n~Line2"), Some("Line1 Line2".to_owned()));
        assert_eq!(clean_gxt_text("NULL"), None);
        assert_eq!(clean_gxt_text("   "), None);

        let mut list = vec![
            ClothingEntry { hash: 1, name: "White Tee".into(), category: "Tops".into(), category_hash: 0, is_outfit: false },
            ClothingEntry { hash: 2, name: "White Tee".into(), category: "Tops".into(), category_hash: 0, is_outfit: false },
            ClothingEntry { hash: 3, name: "Blue Jeans".into(), category: "Pants".into(), category_hash: 0, is_outfit: false },
        ];
        disambiguate_clothing_names(&mut list);
        assert_eq!(list[0].name, "White Tee");
        assert_eq!(list[1].name, "White Tee (2)");
        assert_eq!(list[2].name, "Blue Jeans");
    }

    #[test]
    fn dollars_have_separators() {
        assert_eq!(dollars(0), "$0");
        assert_eq!(dollars(999), "$999");
        assert_eq!(dollars(100_000), "$100,000");
        assert_eq!(dollars(-1_234_567), "-$1,234,567");
    }

    #[test]
    fn the_cash_package_is_the_largest_up_to_the_target() {
        let p = |id, amount| CashPackage { id, amount, area: 0 };
        assert_eq!(pick_cash_package(&[]), None);
        assert_eq!(pick_cash_package(&[p(1, 500), p(2, 5000), p(3, 250_000)]), Some((p(2, 5000), 20)));
        assert_eq!(pick_cash_package(&[p(1, 100)]), Some((p(1, 100), 20)));
        assert_eq!(pick_cash_package(&[p(1, 30_000)]), Some((p(1, 30_000), 4)));
        assert_eq!(pick_cash_package(&[p(3, 250_000), p(4, 150_000)]), Some((p(4, 150_000), 1)));
    }

    struct Fake {
        base: usize,
    }

    impl Fake {
        fn new() -> Fake {
            let base = unsafe { VirtualAlloc(std::ptr::null(), SPAWN_POOL + 0x1000, MEM_RESERVE, PAGE_READWRITE) } as usize;
            assert_ne!(base, 0);
            Fake { base }
        }

        fn write(&self, at: usize, bytes: &[u8]) {
            let start = (self.base + at) & !0xfff;
            let end = (self.base + at + bytes.len() + 0xfff) & !0xfff;
            unsafe {
                assert!(!VirtualAlloc(start as *const _, end - start, MEM_COMMIT, PAGE_EXECUTE_READWRITE).is_null());
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), (self.base + at) as *mut u8, bytes.len());
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
        }
    }

    #[test]
    fn a_cheat_is_offered_only_on_the_expected_code() {
        let fake = Fake::new();
        assert!(verify_with(fake.base, true).iter().all(|(_, a)| a.is_err()));
        for c in &CHECKS {
            fake.write(c.at, &bytes(c.hex));
        }
        assert!(verify_with(fake.base, true).iter().all(|(_, a)| a.is_ok()));
        // The experimental ped spawn is offered only when switched on.
        let off = verify_with(fake.base, false);
        let spawn = off.iter().find(|(c, _)| *c == Cheat::SpawnTestPed).unwrap();
        assert!(spawn.1.as_ref().unwrap_err().contains("VICTORY_MP_SPAWNTEST"));
        let pull = off.iter().find(|(c, _)| *c == Cheat::PullPed).unwrap();
        assert!(pull.1.as_ref().unwrap_err().contains("VICTORY_MP_SPAWNTEST"));
        assert!(off.iter().filter(|(c, _)| !matches!(c, Cheat::SpawnTestPed | Cheat::PullPed)).all(|(_, a)| a.is_ok()));
        fake.write(NEXT_WEATHER + 3, &[0x90]);
        let allowed = verify_with(fake.base, true);
        for (cheat, a) in &allowed {
            if *cheat == Cheat::NextWeather {
                assert!(a.as_ref().unwrap_err().contains("next weather"));
            } else {
                assert!(a.is_ok(), "{cheat:?}");
            }
        }
        let n = bytes(CHECKS[0].hex).len();
        let code = unsafe { std::slice::from_raw_parts_mut((fake.base + RUN_IN_PHASE) as *mut u8, n) };
        assert_eq!(victory_loader::redirect_code(code, fake.base + RUN_IN_PHASE, 12).unwrap(), 2);
        assert_ne!(code, &bytes(CHECKS[0].hex)[..]);
        let next_w = CHECKS.iter().find(|c| c.at == NEXT_WEATHER).unwrap();
        fake.write(NEXT_WEATHER + 3, &bytes(&next_w.hex[6..8]));
        assert!(verify_with(fake.base, true).iter().all(|(_, a)| a.is_ok()));
        fake.write(RUN_IN_PHASE + 0xc, &[0x90]);
        assert!(verify_with(fake.base, true).iter().all(|(_, a)| a.as_ref().is_err_and(|w| w.contains("task queue"))));
    }

    #[test]
    fn a_thread_has_the_games_queues_by_the_redirected_block() {
        let mut queues = [0usize; 8];
        let mut block = vec![0u8; 0x1408];
        let mut tls = [0usize; 16];
        block[8] = 1;
        block[0x1400..0x1408].copy_from_slice(&(queues.as_ptr() as usize).to_le_bytes());
        tls[12] = block.as_ptr() as usize;
        assert!(!block_has_queues(tls.as_ptr() as usize, 12, None));
        queues[PHASE as usize] = 0x1234;
        assert!(block_has_queues(std::hint::black_box(tls.as_ptr() as usize), 12, None));
        assert!(!block_has_queues(tls.as_ptr() as usize, 0, None));
        block[8] = 0;
        assert!(!block_has_queues(std::hint::black_box(tls.as_ptr() as usize), 12, None));
        std::hint::black_box((&mut queues, &mut tls));
    }

    #[test]
    fn a_queued_cheat_runs_the_games_function_and_reads_back() {
        let fake = Fake::new();
        let b = fake.base;
        fake.write(RUN_IN_PHASE, &[0x48, 0x8b, 0x0a, 0xff, 0x62, 0x08]);
        // Fake weather step + empty weather table for refresh
        let mut step = vec![0x48, 0xb8];
        step.extend(((b + WEATHER_FROM) as u64).to_le_bytes());
        step.extend([0xc7, 0x00, 7, 0, 0, 0, 0xc7, 0x40, 0x04, 8, 0, 0, 0, 0xc3]);
        fake.write(NEXT_WEATHER, &step);
        fake.write(WEATHER_FROM, &[3, 0, 0, 0, 3, 0, 0, 0]);
        fake.write(WEATHER_COUNT, &[0, 0, 0, 0]);
        fake.write(WEATHER_TABLE, &[0; 8]);
        fake.write(WEATHER_LOCKED, &[0]);
        BASE.store(b, Relaxed);
        queue(b, Cheat::NextWeather);
        assert_eq!(feed::last_cheat_outcome(Cheat::NextWeather), Some((Outcome::Applied, "Weather 3/3 -> 7/8.".to_owned())));

        // Clock
        let mut advance = vec![0x48, 0xb8];
        advance.extend(((b + CLOCK_TIME) as u64).to_le_bytes());
        advance.extend([0x89, 0x08, 0xc7, 0x40, 0x04, 0, 0, 0, 0, 0xc3]);
        fake.write(ADVANCE_CLOCK, &advance);
        fake.write(CLOCK_TIME, &[14, 0, 0, 0, 37, 0, 0, 0]);
        queue(b, Cheat::SetHour(21));
        assert_eq!(feed::last_cheat_outcome(Cheat::SetHour(0)), Some((Outcome::Applied, "Clock 14:37 -> 21:00.".to_owned())));

        // Freeze time
        fake.write(CLOCK_PAUSED, &[0]);
        queue(b, Cheat::FreezeTime(true));
        assert_eq!(peek(b + CLOCK_PAUSED, 1), Some(1));
        queue(b, Cheat::FreezeTime(false));
        assert_eq!(peek(b + CLOCK_PAUSED, 1), Some(0));

        // No player yet
        fake.write(PLAYER_PED, &[0; 8]);
        queue(b, Cheat::ClearWanted);
        assert_eq!(feed::last_cheat_outcome(Cheat::ClearWanted).map(|d| d.0), Some(Outcome::Refused));
    }
}
