//! Shared memory layout used by Assetto Corsa Rally.
//!
//! Field order and sizes follow the ACC shared memory interface v1.8
//! (`SPageFilePhysics`, `SPageFileGraphic`, `SPageFileStatic`, `#pragma pack(4)`).
//! Names are converted to snake_case; the original ACC name is given where it
//! differs in more than case. Units are as published by the game; see the
//! crate docs for ACR-specific deviations (Kelvin temperatures etc.).
//!
//! Wheel arrays are ordered FL, FR, RL, RR.

use crate::field::shm_struct;

shm_struct! {
    /// `Local\acpmf_physics`, updated every physics step.
    pub struct Physics {
        pub packet_id: i32,
        pub gas: f32,
        pub brake: f32,
        pub fuel: f32,
        /// 0 = reverse, 1 = neutral, 2 = first gear, ...
        pub gear: i32,
        pub rpms: i32,
        /// Radians.
        pub steer_angle: f32,
        pub speed_kmh: f32,
        pub velocity: [f32; 3],
        /// X lateral, Y longitudinal, Z vertical.
        pub acc_g: [f32; 3],
        pub wheel_slip: [f32; 4],
        pub wheel_load: [f32; 4],
        pub wheels_pressure: [f32; 4],
        pub wheel_angular_speed: [f32; 4],
        pub tyre_wear: [f32; 4],
        pub tyre_dirty_level: [f32; 4],
        /// Kelvin in ACR.
        pub tyre_core_temperature: [f32; 4],
        /// Not populated by ACR.
        pub camber_rad: [f32; 4],
        pub suspension_travel: [f32; 4],
        pub drs: f32,
        pub tc: f32,
        pub heading: f32,
        pub pitch: f32,
        pub roll: f32,
        pub cg_height: f32,
        pub car_damage: [f32; 5],
        pub number_of_tyres_out: i32,
        pub pit_limiter_on: i32,
        pub abs: f32,
        pub kers_charge: f32,
        pub kers_input: f32,
        pub auto_shifter_on: i32,
        /// Not populated by ACR.
        pub ride_height: [f32; 2],
        pub turbo_boost: f32,
        pub ballast: f32,
        pub air_density: f32,
        pub air_temp: f32,
        pub road_temp: f32,
        pub local_angular_vel: [f32; 3],
        pub final_ff: f32,
        pub performance_meter: f32,
        pub engine_brake: i32,
        pub ers_recovery_level: i32,
        pub ers_power_level: i32,
        pub ers_heat_charging: i32,
        pub ers_is_charging: i32,
        pub kers_current_kj: f32,
        pub drs_available: i32,
        pub drs_enabled: i32,
        /// Kelvin in ACR.
        pub brake_temp: [f32; 4],
        pub clutch: f32,
        /// Not populated by ACR.
        pub tyre_temp_i: [f32; 4],
        /// Not populated by ACR.
        pub tyre_temp_m: [f32; 4],
        /// Not populated by ACR.
        pub tyre_temp_o: [f32; 4],
        pub is_ai_controlled: i32,
        pub tyre_contact_point: [[f32; 3]; 4],
        pub tyre_contact_normal: [[f32; 3]; 4],
        pub tyre_contact_heading: [[f32; 3]; 4],
        pub brake_bias: f32,
        pub local_velocity: [f32; 3],
        /// ACC: `P2PActivations`.
        pub p2p_activations: i32,
        /// ACC: `P2PStatus`.
        pub p2p_status: i32,
        pub current_max_rpm: i32,
        pub mz: [f32; 4],
        pub fx: [f32; 4],
        pub fy: [f32; 4],
        pub slip_ratio: [f32; 4],
        pub slip_angle: [f32; 4],
        /// ACC: `tcinAction`.
        pub tc_in_action: i32,
        pub abs_in_action: i32,
        pub suspension_damage: [f32; 4],
        /// Kelvin in ACR.
        pub tyre_temp: [f32; 4],
        /// Kelvin in ACR.
        pub water_temp: f32,
        pub brake_pressure: [f32; 4],
        pub front_brake_compound: i32,
        pub rear_brake_compound: i32,
        /// Unknown scale in ACR (~1e-5 when fresh).
        pub pad_life: [f32; 4],
        /// Unknown scale in ACR.
        pub disc_life: [f32; 4],
        pub ignition_on: i32,
        pub starter_engine_on: i32,
        pub is_engine_running: i32,
        pub kerb_vibration: f32,
        pub slip_vibrations: f32,
        pub g_vibrations: f32,
        pub abs_vibrations: f32,
    }
}

shm_struct! {
    /// `Local\acpmf_graphics`, updated every rendered frame.
    pub struct Graphics {
        pub packet_id: i32,
        /// See [`crate::Status`].
        pub status: i32,
        /// ACC session type (-1 unknown, 0 practice, 1 qualify, 2 race, 3 hotlap, ...).
        pub session: i32,
        pub current_time: [u16; 15],
        pub last_time: [u16; 15],
        pub best_time: [u16; 15],
        pub split: [u16; 15],
        pub completed_laps: i32,
        pub position: i32,
        /// Milliseconds.
        pub i_current_time: i32,
        pub i_last_time: i32,
        pub i_best_time: i32,
        pub session_time_left: f32,
        /// Metres.
        pub distance_traveled: f32,
        pub is_in_pit: i32,
        pub current_sector_index: i32,
        pub last_sector_time: i32,
        pub number_of_laps: i32,
        pub tyre_compound: [u16; 33],
        pub _pad0: u16,
        pub replay_time_multiplier: f32,
        pub normalized_car_position: f32,
        pub active_cars: i32,
        /// World coordinates (x, y, z) of each car; index via `car_id` / `player_car_id`.
        pub car_coordinates: [[f32; 3]; 60],
        pub car_id: [i32; 60],
        pub player_car_id: i32,
        pub penalty_time: f32,
        pub flag: i32,
        pub penalty: i32,
        pub ideal_line_on: i32,
        pub is_in_pit_lane: i32,
        pub surface_grip: f32,
        pub mandatory_pit_done: i32,
        pub wind_speed: f32,
        pub wind_direction: f32,
        pub is_setup_menu_visible: i32,
        pub main_display_index: i32,
        pub secondary_display_index: i32,
        /// ACC: `TC` (setting level).
        pub tc_level: i32,
        /// ACC: `TCCut`.
        pub tc_cut: i32,
        /// ACC: `EngineMap`.
        pub engine_map: i32,
        /// ACC: `ABS` (setting level).
        pub abs_level: i32,
        pub fuel_x_lap: f32,
        pub rain_lights: i32,
        pub flashing_lights: i32,
        pub lights_stage: i32,
        /// Kelvin in ACR.
        pub exhaust_temperature: f32,
        pub wiper_lv: i32,
        pub driver_stint_total_time_left: i32,
        pub driver_stint_time_left: i32,
        pub rain_tyres: i32,
        pub session_index: i32,
        pub used_fuel: f32,
        pub delta_lap_time: [u16; 15],
        pub _pad1: u16,
        pub i_delta_lap_time: i32,
        pub estimated_lap_time: [u16; 15],
        pub _pad2: u16,
        pub i_estimated_lap_time: i32,
        pub is_delta_positive: i32,
        pub i_split: i32,
        pub is_valid_lap: i32,
        pub fuel_estimated_laps: f32,
        pub track_status: [u16; 33],
        pub _pad3: u16,
        pub missing_mandatory_pits: i32,
        pub clock: f32,
        pub direction_lights_left: i32,
        pub direction_lights_right: i32,
        pub global_yellow: i32,
        pub global_yellow1: i32,
        pub global_yellow2: i32,
        pub global_yellow3: i32,
        pub global_white: i32,
        pub global_green: i32,
        pub global_chequered: i32,
        pub global_red: i32,
        pub mfd_tyre_set: i32,
        pub mfd_fuel_to_add: f32,
        pub mfd_tyre_pressure_lf: f32,
        pub mfd_tyre_pressure_rf: f32,
        pub mfd_tyre_pressure_lr: f32,
        pub mfd_tyre_pressure_rr: f32,
        pub track_grip_status: i32,
        pub rain_intensity: i32,
        pub rain_intensity_in_10min: i32,
        pub rain_intensity_in_30min: i32,
        pub current_tyre_set: i32,
        pub strategy_tyre_set: i32,
        pub gap_ahead: i32,
        pub gap_behind: i32,
    }
}

shm_struct! {
    /// `Local\acpmf_static`, written once per session (all zeros in menus).
    pub struct Static {
        pub sm_version: [u16; 15],
        pub ac_version: [u16; 15],
        pub number_of_sessions: i32,
        pub num_cars: i32,
        pub car_model: [u16; 33],
        pub track: [u16; 33],
        pub player_name: [u16; 33],
        pub player_surname: [u16; 33],
        pub player_nick: [u16; 33],
        pub _pad0: u16,
        pub sector_count: i32,
        pub max_torque: f32,
        pub max_power: f32,
        pub max_rpm: i32,
        pub max_fuel: f32,
        pub suspension_max_travel: [f32; 4],
        pub tyre_radius: [f32; 4],
        pub max_turbo_boost: f32,
        pub deprecated_1: f32,
        pub deprecated_2: f32,
        pub penalties_enabled: i32,
        pub aid_fuel_rate: f32,
        pub aid_tire_rate: f32,
        pub aid_mechanical_damage: f32,
        pub allow_tyre_blankets: f32,
        pub aid_stability: f32,
        pub aid_autoclutch: i32,
        pub aid_auto_blip: i32,
        pub has_drs: i32,
        pub has_ers: i32,
        pub has_kers: i32,
        pub kers_max_j: f32,
        pub engine_brake_settings_count: i32,
        pub ers_power_controller_count: i32,
        pub track_spline_length: f32,
        pub track_configuration: [u16; 33],
        pub _pad1: u16,
        pub ers_max_j: f32,
        pub is_timed_race: i32,
        pub has_extra_lap: i32,
        pub car_skin: [u16; 33],
        pub _pad2: u16,
        pub reversed_grid_positions: i32,
        pub pit_window_start: i32,
        pub pit_window_end: i32,
        pub is_online: i32,
        pub dry_tyres_name: [u16; 33],
        pub wet_tyres_name: [u16; 33],
    }
}

// Sizes measured from the running game by the community (800 / 1588 / 820)
// and offsets that were cross-checked against byte probes.
const _: () = {
    use core::mem::offset_of;
    assert!(size_of::<Physics>() == 800);
    assert!(size_of::<Graphics>() == 1588);
    assert!(size_of::<Static>() == 820);

    assert!(offset_of!(Physics, current_max_rpm) == 588);
    assert!(offset_of!(Physics, tyre_temp) == 696);
    assert!(offset_of!(Physics, abs_vibrations) == 796);

    assert!(offset_of!(Graphics, status) == 4);
    assert!(offset_of!(Graphics, completed_laps) == 132);
    assert!(offset_of!(Graphics, car_coordinates) == 256);
    assert!(offset_of!(Graphics, used_fuel) == 1324);
    assert!(offset_of!(Graphics, gap_behind) == 1584);

    assert!(offset_of!(Static, car_model) == 68);
    assert!(offset_of!(Static, track) == 134);
    assert!(offset_of!(Static, sector_count) == 400);
    assert!(offset_of!(Static, wet_tyres_name) == 754);
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FieldDesc, Page};
    use zerocopy::{FromBytes, FromZeros, IntoBytes};

    /// Fields must tile the struct exactly: contiguous, no overlaps, no gaps.
    fn assert_fields_tile(fields: &[FieldDesc], size: usize) {
        let mut end = 0;
        for f in fields {
            assert_eq!(f.offset, end, "gap or overlap before field {}", f.name);
            end = f.offset + f.byte_len();
        }
        assert_eq!(end, size, "fields do not cover the whole struct");
    }

    #[test]
    fn field_tables_cover_structs() {
        for page in Page::ALL {
            assert_fields_tile(page.fields(), page.size());
        }
    }

    #[test]
    fn round_trip_through_bytes() {
        let mut p = Physics::new_zeroed();
        p.packet_id = 42;
        p.rpms = 7000;
        p.water_temp = 360.0;
        let bytes = p.as_bytes().to_vec();
        let back = Physics::read_from_bytes(&bytes).unwrap();
        assert_eq!(back.packet_id, 42);
        assert_eq!(back.rpms, 7000);
        assert_eq!(back.water_temp, 360.0);
    }

    #[test]
    fn field_format() {
        let mut s = Static::new_zeroed();
        for (dst, src) in s.car_model.iter_mut().zip("Lancia Stratos".encode_utf16()) {
            *dst = src;
        }
        let f = Static::FIELDS
            .iter()
            .find(|f| f.name == "car_model")
            .unwrap();
        assert_eq!(f.format(s.as_bytes()), "\"Lancia Stratos\"");
    }
}
