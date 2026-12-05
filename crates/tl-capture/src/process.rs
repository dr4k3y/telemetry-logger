//! Game-neutral helpers for [`GameSource`](crate::GameSource) implementations:
//! watching the producer process and hashing session identities.

use std::io;

use tl_win::{ProcessWatch, SharedMapping, find_process};

/// Without a process handle, the process list is scanned on every this many
/// [`GameProcess::alive`] calls (~5 s at one call per second): a scan costs
/// real CPU time.
const SCAN_EVERY: u32 = 5;

/// The process that publishes a game's shared memory (the game or its
/// simulator), watched to notice when it exits: open mapping handles keep the
/// memory alive, frozen, after the producer is gone.
pub struct GameProcess {
    watch: Option<ProcessWatch>,
    /// Executable to look for when there is no handle (`None`: never scan).
    exe: Option<&'static str>,
    checks: u32,
}

impl GameProcess {
    /// The running game `exe` (case-insensitive), or `Ok(None)` if it is not
    /// running. If the process cannot be opened (e.g. it runs elevated),
    /// [`alive`](Self::alive) falls back to occasional process-list scans.
    pub fn find(exe: &'static str) -> io::Result<Option<Self>> {
        let Some(pid) = find_process(exe)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            watch: ProcessWatch::open(pid).ok(),
            exe: Some(exe),
            checks: 0,
        }))
    }

    /// A simulator that publishes its process id as an `i32` in the mapping
    /// `pid_mapping`. Without it the simulator counts as always alive.
    pub fn simulator(pid_mapping: &str) -> Self {
        Self {
            watch: simulator_pid(pid_mapping).and_then(|pid| ProcessWatch::open(pid).ok()),
            exe: None,
            checks: 0,
        }
    }

    /// The producer of a game's mappings: the simulator if `simulated`,
    /// otherwise the running game `exe` (`Ok(None)` if it is not running).
    /// Games with shared mapping names (AC1/ACC) need the exe check, so
    /// the real game is never taken for the simulator.
    pub fn producer(
        simulated: bool,
        exe: &'static str,
        sim_pid_mapping: &str,
    ) -> io::Result<Option<Self>> {
        if simulated {
            Ok(Some(Self::simulator(sim_pid_mapping)))
        } else {
            Self::find(exe)
        }
    }

    /// Whether the process is still running. Costs one system call with a
    /// handle; otherwise every [`SCAN_EVERY`]th call scans the process list.
    pub fn alive(&mut self) -> bool {
        match (&self.watch, self.exe) {
            (Some(w), _) => !w.has_exited(),
            (None, Some(exe)) => {
                self.checks = self.checks.wrapping_add(1);
                !self.checks.is_multiple_of(SCAN_EVERY)
                    || find_process(exe).is_ok_and(|p| p.is_some())
            }
            (None, None) => true,
        }
    }
}

/// Process id a simulator published in the mapping `name` (`None` if the
/// mapping does not exist or holds no id).
pub fn simulator_pid(name: &str) -> Option<u32> {
    let map = SharedMapping::open_read(name, 4).ok()?;
    u32::try_from(map.read_i32(0)).ok().filter(|&pid| pid != 0)
}

/// 64-bit FNV-1a hash, used for session keys (stable across runs and builds).
pub fn fnv1a<'a>(bytes: impl IntoIterator<Item = &'a u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Turns a missing mapping (`NotFound`) into `Ok(None)`. Other errors stay errors.
pub fn not_found_as_none<T>(r: io::Result<T>) -> io::Result<Option<T>> {
    match r {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_known_values() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn simulator_pid_from_mapping() {
        let name = format!("Local\\tl_capture_test_pid_{}", std::process::id());
        assert_eq!(simulator_pid(&name), None);
        let mut m = tl_win::OwnedMapping::create(&name, 4).unwrap();
        assert_eq!(simulator_pid(&name), None, "zero is no id");
        m.write_i32(0, 1234);
        assert_eq!(simulator_pid(&name), Some(1234));
        let mut sim = GameProcess::simulator(&name);
        // Pid 1234 most likely does not exist or cannot be opened; either way
        // a simulator without a handle never scans and stays alive.
        if sim.watch.is_none() {
            assert!((0..10).all(|_| sim.alive()));
        }
    }

    #[test]
    fn finds_and_watches_the_current_process() {
        let exe = std::env::current_exe().unwrap();
        let name: &'static str = exe.file_name().unwrap().to_str().unwrap().to_owned().leak();
        let mut p = GameProcess::find(name).unwrap().expect("own process");
        assert!(p.alive());
        assert!(
            GameProcess::find("no-such-process-tl.exe")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn not_found_is_none_and_other_errors_stay() {
        assert_eq!(not_found_as_none(Ok(7)).unwrap(), Some(7));
        let missing = io::Error::from(io::ErrorKind::NotFound);
        assert_eq!(not_found_as_none::<u8>(Err(missing)).unwrap(), None);
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        let err = not_found_as_none::<u8>(Err(denied)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn without_a_handle_only_every_fifth_call_scans() {
        let mut p = GameProcess {
            watch: None,
            exe: Some("no-such-process-tl.exe"),
            checks: 0,
        };
        let alive: Vec<bool> = (0..10).map(|_| p.alive()).collect();
        assert_eq!(
            alive,
            [true, true, true, true, false, true, true, true, true, false]
        );
    }
}
