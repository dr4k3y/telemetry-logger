//! Le Mans Ultimate shared memory layout (`LMU_Data`).
//!
//! Own bindings written from the structure documentation in the game's
//! `Support\SharedMemoryInterface` folder (that header may not be
//! redistributed, so it is not part of this repository). The game packs the
//! structures with `#pragma pack(4)`; `long` is 32-bit and pointers 64-bit.
//! Offsets are pinned by the assertions at the end of this file and were
//! checked against the game's header with `tools/lmu-layout-check.py`.
//!
//! Names drop the `m` prefix and use snake_case. Strings are 8-bit `char`
//! arrays, booleans are bytes. Coordinates: left-handed, +y up; the local
//! vehicle frame has +x to the left, +y up and +z to the back.

use core::mem::{offset_of, size_of};

use zerocopy::{FromBytes, Immutable, IntoBytes, KnownLayout};

/// `TelemVect3`.
#[derive(Debug, Clone, Copy, Default, PartialEq, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// `TelemWheelV01`: one wheel (FL, FR, RL, RR).
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct Wheel {
    /// Metres.
    pub suspension_deflection: f64,
    /// Metres.
    pub ride_height: f64,
    /// Pushrod load, N.
    pub susp_force: f64,
    /// Celsius.
    pub brake_temp: f64,
    /// 0..1.
    pub brake_pressure: f64,
    /// rad/s.
    pub rotation: f64,
    pub lateral_patch_vel: f64,
    pub longitudinal_patch_vel: f64,
    pub lateral_ground_vel: f64,
    pub longitudinal_ground_vel: f64,
    /// Radians.
    pub camber: f64,
    pub lateral_force: f64,
    pub longitudinal_force: f64,
    pub tire_load: f64,
    pub grip_fract: f64,
    /// kPa.
    pub pressure: f64,
    /// Kelvin; left, centre, right.
    pub temperature: [f64; 3],
    /// 0..1 of maximum wear.
    pub wear: f64,
    pub terrain_name: [u8; 16],
    pub surface_type: u8,
    pub flat: u8,
    pub detached: u8,
    /// Centimetres.
    pub static_undeflected_radius: u8,
    pub vertical_tire_deflection: f64,
    pub wheel_y_location: f64,
    /// Radians.
    pub toe: f64,
    /// Kelvin.
    pub tire_carcass_temperature: f64,
    /// Kelvin.
    pub tire_inner_layer_temperature: [f64; 3],
    pub optimal_temp: f32,
    pub compound_index: u8,
    pub compound_type: u8,
    pub expansion: [u8; 18],
}

/// `TelemInfoV01`: telemetry of one vehicle.
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct Telemetry {
    pub id: i32,
    pub delta_time: f64,
    /// Game session time (s); changes with every telemetry update.
    pub elapsed_time: f64,
    pub lap_number: i32,
    pub lap_start_et: f64,
    pub vehicle_name: [u8; 64],
    pub track_name: [u8; 64],
    /// World position, m.
    pub pos: Vec3,
    /// m/s in the local vehicle frame.
    pub local_vel: Vec3,
    /// m/s² in the local vehicle frame.
    pub local_accel: Vec3,
    pub ori: [Vec3; 3],
    pub local_rot: Vec3,
    pub local_rot_accel: Vec3,
    /// -1 reverse, 0 neutral, 1+ forward.
    pub gear: i32,
    pub engine_rpm: f64,
    pub engine_water_temp: f64,
    pub engine_oil_temp: f64,
    pub clutch_rpm: f64,
    pub unfiltered_throttle: f64,
    pub unfiltered_brake: f64,
    pub unfiltered_steering: f64,
    pub unfiltered_clutch: f64,
    pub filtered_throttle: f64,
    pub filtered_brake: f64,
    pub filtered_steering: f64,
    pub filtered_clutch: f64,
    pub steering_shaft_torque: f64,
    pub front_3rd_deflection: f64,
    pub rear_3rd_deflection: f64,
    pub front_wing_height: f64,
    pub front_ride_height: f64,
    pub rear_ride_height: f64,
    pub drag: f64,
    pub front_downforce: f64,
    pub rear_downforce: f64,
    pub fuel: f64,
    pub engine_max_rpm: f64,
    pub scheduled_stops: u8,
    pub overheating: u8,
    pub detached: u8,
    pub headlights: u8,
    pub dent_severity: [u8; 8],
    pub last_impact_et: f64,
    pub last_impact_magnitude: f64,
    pub last_impact_pos: Vec3,
    pub engine_torque: f64,
    pub current_sector: i32,
    pub speed_limiter: u8,
    pub max_gears: u8,
    pub front_tire_compound_index: u8,
    pub rear_tire_compound_index: u8,
    pub fuel_capacity: f64,
    pub front_flap_activated: u8,
    pub rear_flap_activated: u8,
    pub rear_flap_legal_status: u8,
    pub ignition_starter: u8,
    pub front_tire_compound_name: [u8; 18],
    pub rear_tire_compound_name: [u8; 18],
    pub speed_limiter_available: u8,
    pub anti_stall_activated: u8,
    pub unused: [u8; 2],
    pub visual_steering_wheel_range: f32,
    pub rear_brake_bias: f64,
    pub turbo_boost_pressure: f64,
    pub physics_to_graphics_offset: [f32; 3],
    pub physical_steering_wheel_range: f32,
    pub delta_best: f64,
    pub battery_charge_fraction: f64,
    pub electric_boost_motor_torque: f64,
    pub electric_boost_motor_rpm: f64,
    pub electric_boost_motor_temperature: f64,
    pub electric_boost_water_temperature: f64,
    pub electric_boost_motor_state: u8,
    pub lap_invalidated: u8,
    pub abs_active: u8,
    pub tc_active: u8,
    pub speed_limiter_active: u8,
    pub wiper_state: u8,
    pub tc: u8,
    pub tc_max: u8,
    pub tc_slip: u8,
    pub tc_slip_max: u8,
    pub tc_cut: u8,
    pub tc_cut_max: u8,
    pub abs: u8,
    pub abs_max: u8,
    pub motor_map: u8,
    pub motor_map_max: u8,
    pub migration: u8,
    pub migration_max: u8,
    pub front_anti_sway: u8,
    pub front_anti_sway_max: u8,
    pub rear_anti_sway: u8,
    pub rear_anti_sway_max: u8,
    pub lift_and_coast_progress: u8,
    pub track_limits_steps: u8,
    /// kW.
    pub regen: f32,
    pub soc: f32,
    pub virtual_energy: f32,
    pub time_gap_car_ahead: f32,
    pub time_gap_car_behind: f32,
    pub time_gap_place_ahead: f32,
    pub time_gap_place_behind: f32,
    pub vehicle_model: [u8; 30],
    pub vehicle_class: u8,
    pub vehicle_championship: u8,
    pub expansion: [u8; 20],
    pub wheel: [Wheel; 4],
}

/// `VehicleScoringInfoV01`: scoring of one vehicle.
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct VehicleScoring {
    pub id: i32,
    pub driver_name: [u8; 32],
    pub vehicle_name: [u8; 64],
    pub total_laps: i16,
    /// 0 = sector 3, 1 = sector 1, 2 = sector 2.
    pub sector: i8,
    pub finish_status: i8,
    /// Distance around the track, m.
    pub lap_dist: f64,
    pub path_lateral: f64,
    pub track_edge: f64,
    pub best_sector1: f64,
    pub best_sector2: f64,
    pub best_lap_time: f64,
    pub last_sector1: f64,
    pub last_sector2: f64,
    pub last_lap_time: f64,
    pub cur_sector1: f64,
    pub cur_sector2: f64,
    pub num_pitstops: i16,
    pub num_penalties: i16,
    pub is_player: u8,
    /// -1 nobody, 0 local player, 1 local AI, 2 remote, 3 replay.
    pub control: i8,
    pub in_pits: u8,
    pub place: u8,
    pub vehicle_class: [u8; 32],
    pub time_behind_next: f64,
    pub laps_behind_next: i32,
    pub time_behind_leader: f64,
    pub laps_behind_leader: i32,
    pub lap_start_et: f64,
    pub pos: Vec3,
    pub local_vel: Vec3,
    pub local_accel: Vec3,
    pub ori: [Vec3; 3],
    pub local_rot: Vec3,
    pub local_rot_accel: Vec3,
    pub headlights: u8,
    pub pit_state: u8,
    pub server_scored: u8,
    pub individual_phase: u8,
    pub qualification: i32,
    pub time_into_lap: f64,
    pub estimated_lap_time: f64,
    pub pit_group: [u8; 24],
    pub flag: u8,
    pub under_yellow: u8,
    pub count_lap_flag: u8,
    pub in_garage_stall: u8,
    pub upgrade_pack: [u8; 16],
    pub pit_lap_dist: f32,
    pub best_lap_sector1: f32,
    pub best_lap_sector2: f32,
    pub steam_id: u64,
    pub veh_filename: [u8; 32],
    pub attack_mode: i16,
    pub fuel_fraction: u8,
    pub drs_state: u8,
    pub expansion: [u8; 4],
}

/// `ScoringInfoV01`: session scoring.
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct Scoring {
    pub track_name: [u8; 64],
    /// 0 test day, 1-4 practice, 5-8 qualifying, 9 warm-up, 10-13 race.
    pub session: i32,
    pub current_et: f64,
    pub end_et: f64,
    pub max_laps: i32,
    /// Track length, m.
    pub lap_dist: f64,
    /// Pointer in the game's address space (meaningless here).
    pub results_stream: u64,
    pub num_vehicles: i32,
    /// 0 before session ... 5 green flag ... 8 session over, 9 paused.
    pub game_phase: u8,
    pub yellow_flag_state: i8,
    pub sector_flag: [i8; 3],
    pub start_light: u8,
    pub num_red_lights: u8,
    /// Driving (as opposed to at the monitor / garage screen).
    pub in_realtime: u8,
    pub player_name: [u8; 32],
    pub plr_file_name: [u8; 64],
    pub dark_cloud: f64,
    pub raining: f64,
    /// Celsius.
    pub ambient_temp: f64,
    /// Celsius.
    pub track_temp: f64,
    pub wind: Vec3,
    pub min_path_wetness: f64,
    pub max_path_wetness: f64,
    pub game_mode: u8,
    pub is_password_protected: u8,
    pub server_port: u16,
    pub server_public_ip: u32,
    pub max_players: i32,
    pub server_name: [u8; 32],
    pub start_et: f32,
    pub avg_path_wetness: f64,
    pub session_time_remaining: f32,
    pub time_of_day: f32,
    pub is_fixed_setup: u8,
    pub track_grip_level: u8,
    pub cloud_coverage: u8,
    pub track_limits_steps_per_penalty: u8,
    pub track_limits_steps_per_point: u8,
    pub expansion: [u8; 187],
    /// Pointer in the game's address space (meaningless here).
    pub vehicle: u64,
}

/// What the logger records from the scoring block: the session scoring and
/// the player's vehicle scoring.
#[derive(Debug, Clone, Copy, FromBytes, IntoBytes, Immutable, KnownLayout)]
#[repr(C, packed(4))]
pub struct ScoringFrame {
    pub info: Scoring,
    pub player: VehicleScoring,
}

/// Number of vehicle slots in the telemetry and scoring arrays.
pub const MAX_VEHICLES: usize = 104;

// Offsets inside `LMU_Data` (`SharedMemoryLayout`). The block structs are
// declared outside the header's `#pragma pack(4)`, so they use the default
// 8-byte alignment (which moves the `size_t` after `ScoringInfoV01`).

const fn align8(n: usize) -> usize {
    n.div_ceil(8) * 8
}

/// `SharedMemoryGeneric`: event queue (16 × u32), game version, FFB torque,
/// application state (260 bytes).
pub const GENERIC_OFFSET: usize = 0;
pub const GENERIC_SIZE: usize = 332;
/// `generic.gameVersion`.
pub const GAME_VERSION_OFFSET: usize = GENERIC_OFFSET + 64;
/// `generic.appInfo.mOptionsLocation`: 0 main UI, 1 track loading, 2 monitor, 3 on track.
pub const OPTIONS_LOCATION_OFFSET: usize = GENERIC_OFFSET + 72 + 24;
/// `SharedMemoryPathData`: five `MAX_PATH` strings.
pub const PATHS_OFFSET: usize = GENERIC_OFFSET + GENERIC_SIZE;
pub const PATHS_SIZE: usize = 5 * 260;
/// `SharedMemoryScoringData`.
pub const SCORING_OFFSET: usize = PATHS_OFFSET + PATHS_SIZE;
/// `scoring.vehScoringInfo[0]` (after `ScoringInfoV01` and an 8-aligned `size_t`).
pub const VEHICLE_SCORING_OFFSET: usize = SCORING_OFFSET + align8(size_of::<Scoring>()) + 8;
pub const SCORING_BLOCK_SIZE: usize =
    align8(align8(size_of::<Scoring>()) + 8 + MAX_VEHICLES * size_of::<VehicleScoring>() + 65536);
/// `SharedMemoryTelemetryData`: active vehicles (u8), player index (u8),
/// player has vehicle (bool), then the telemetry array at the next 4-byte boundary.
pub const TELEMETRY_OFFSET: usize = SCORING_OFFSET + SCORING_BLOCK_SIZE;
pub const ACTIVE_VEHICLES_OFFSET: usize = TELEMETRY_OFFSET;
pub const PLAYER_INDEX_OFFSET: usize = TELEMETRY_OFFSET + 1;
pub const PLAYER_HAS_VEHICLE_OFFSET: usize = TELEMETRY_OFFSET + 2;
pub const TELEM_ARRAY_OFFSET: usize = TELEMETRY_OFFSET + 4;
/// Size of the whole mapping.
pub const LAYOUT_SIZE: usize = align8(TELEM_ARRAY_OFFSET + MAX_VEHICLES * size_of::<Telemetry>());

/// Offset of vehicle `i`'s telemetry.
pub const fn telemetry_offset(i: usize) -> usize {
    TELEM_ARRAY_OFFSET + i * size_of::<Telemetry>()
}

/// Offset of vehicle slot `i`'s scoring.
pub const fn vehicle_scoring_offset(i: usize) -> usize {
    VEHICLE_SCORING_OFFSET + i * size_of::<VehicleScoring>()
}

// Pinned against the game's header (tools/lmu-layout-check.py).
const _: () = {
    assert!(size_of::<Vec3>() == 24);
    assert!(size_of::<Wheel>() == 260);
    assert!(offset_of!(Wheel, temperature) == 128);
    assert!(offset_of!(Wheel, terrain_name) == 160);
    assert!(offset_of!(Wheel, vertical_tire_deflection) == 180);
    assert!(offset_of!(Wheel, optimal_temp) == 236);
    assert!(size_of::<Telemetry>() == 1888);
    assert!(offset_of!(Telemetry, elapsed_time) == 12);
    assert!(offset_of!(Telemetry, lap_number) == 20);
    assert!(offset_of!(Telemetry, pos) == 160);
    assert!(offset_of!(Telemetry, gear) == 352);
    assert!(offset_of!(Telemetry, engine_rpm) == 356);
    assert!(offset_of!(Telemetry, fuel) == 524);
    assert!(offset_of!(Telemetry, engine_torque) == 592);
    assert!(offset_of!(Telemetry, visual_steering_wheel_range) == 660);
    assert!(offset_of!(Telemetry, electric_boost_motor_state) == 744);
    assert!(offset_of!(Telemetry, regen) == 768);
    assert!(offset_of!(Telemetry, vehicle_model) == 796);
    assert!(offset_of!(Telemetry, wheel) == 848);
    assert!(size_of::<VehicleScoring>() == 584);
    assert!(offset_of!(VehicleScoring, lap_dist) == 104);
    assert!(offset_of!(VehicleScoring, num_pitstops) == 192);
    assert!(offset_of!(VehicleScoring, time_behind_next) == 232);
    assert!(offset_of!(VehicleScoring, pos) == 264);
    assert!(offset_of!(VehicleScoring, qualification) == 460);
    assert!(offset_of!(VehicleScoring, steam_id) == 536);
    assert!(size_of::<Scoring>() == 548);
    assert!(offset_of!(Scoring, current_et) == 68);
    assert!(offset_of!(Scoring, lap_dist) == 88);
    assert!(offset_of!(Scoring, game_phase) == 108);
    assert!(offset_of!(Scoring, in_realtime) == 115);
    assert!(offset_of!(Scoring, player_name) == 116);
    assert!(offset_of!(Scoring, game_mode) == 284);
    assert!(offset_of!(Scoring, avg_path_wetness) == 332);
    assert!(offset_of!(Scoring, vehicle) == 540);
    assert!(SCORING_OFFSET == 1632);
    assert!(VEHICLE_SCORING_OFFSET == 2192);
    assert!(TELEMETRY_OFFSET == 128_464);
    assert!(TELEM_ARRAY_OFFSET == 128_468);
    assert!(LAYOUT_SIZE == 324_824);
};
