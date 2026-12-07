//! A fake game shared by the tests of this crate.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};

use crate::source::{LiveSource, LiveState};

/// What the fake game reports; a test changes it between polls.
#[derive(Default)]
pub struct Script {
    pub running: bool,
    pub alive: bool,
    pub state: LiveState,
    pub track: Option<String>,
}

pub type Shared = Arc<Mutex<Script>>;

/// A fake `LiveSource`: attach, liveness, state and track follow a [`Script`],
/// and pages come from memory.
pub struct Fake {
    script: Shared,
    attached: bool,
    pages: HashMap<&'static str, Vec<u8>>,
    reads: HashMap<String, usize>,
    pub failing: Vec<&'static str>,
}

impl Fake {
    /// A game that is not running yet, without pages.
    pub fn scripted(script: Shared) -> Self {
        Fake {
            script,
            attached: false,
            pages: HashMap::new(),
            reads: HashMap::new(),
            failing: Vec::new(),
        }
    }

    /// An attached, running game with pages "a" (throttle, brake) and "b"
    /// (speed, rpm), all f32 zero.
    pub fn new() -> Self {
        let script = Shared::default();
        {
            let mut s = script.lock().unwrap();
            s.running = true;
            s.alive = true;
        }
        let mut f = Fake {
            attached: true,
            ..Fake::scripted(script)
        };
        for page in ["a", "b"] {
            f.set(page, 0, 0.0);
            f.set(page, 4, 0.0);
        }
        f
    }

    pub fn set(&mut self, page: &'static str, offset: usize, v: f32) {
        let p = self.pages.entry(page).or_default();
        p.resize(8, 0);
        p[offset..offset + 4].copy_from_slice(&v.to_le_bytes());
    }

    pub fn reads(&self, page: &str) -> usize {
        self.reads.get(page).copied().unwrap_or(0)
    }
}

impl LiveSource for Fake {
    fn game_id(&self) -> &'static str {
        "acr"
    }

    fn attach(&mut self) -> io::Result<bool> {
        self.attached = self.script.lock().unwrap().running;
        Ok(self.attached)
    }

    fn detach(&mut self) {
        self.attached = false;
    }

    fn is_attached(&self) -> bool {
        self.attached
    }

    fn alive(&mut self) -> bool {
        self.script.lock().unwrap().alive
    }

    fn poll(&mut self, _now: f64) -> LiveState {
        self.script.lock().unwrap().state
    }

    fn track(&mut self) -> Option<String> {
        self.script.lock().unwrap().track.clone()
    }

    fn read_page(&mut self, page: &str, buf: &mut Vec<u8>) -> bool {
        *self.reads.entry(page.to_string()).or_default() += 1;
        if self.failing.contains(&page) {
            return false;
        }
        match self.pages.get(page) {
            Some(p) => {
                buf.clear();
                buf.extend_from_slice(p);
                true
            }
            None => false,
        }
    }
}
