//! Event kinds written by the capture pipeline (see [`tl_format::Event`]).

use crate::source::Phase;

/// Recording started. Data: empty.
pub const RECORDING_START: u16 = 1;
/// Game phase changed while recording. Data: `[Phase as u8]`.
pub const PHASE: u16 = 2;
/// Recording stopped. Data: UTF-8 reason.
pub const RECORDING_STOP: u16 = 3;

pub(crate) fn phase_data(phase: Phase) -> Vec<u8> {
    vec![phase as u8]
}
