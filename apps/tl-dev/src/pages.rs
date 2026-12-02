//! Opening and reading the live ACR pages.

use anyhow::{Context, Result, bail};
use tl_acr::{CONFLICTING_PROCESSES, Names, PROCESS_NAME, Page};
use tl_win::{CopyOutcome, SharedMapping, find_process};

/// Make sure the `Local\acpmf_*` mappings most likely belong to ACR.
pub fn check_game(force: bool) -> Result<()> {
    for other in CONFLICTING_PROCESSES {
        if find_process(other)?.is_some() {
            eprintln!("WARNING: {other} is running and publishes the same shared memory names.");
        }
    }
    match find_process(PROCESS_NAME)? {
        Some(pid) => println!("{PROCESS_NAME} is running (pid {pid})"),
        None if force => eprintln!("WARNING: {PROCESS_NAME} not found, continuing (--force)."),
        None => bail!("{PROCESS_NAME} is not running. Start the game, or pass --force."),
    }
    Ok(())
}

/// A live, read-only page.
pub struct LivePage {
    pub page: Page,
    pub map: SharedMapping,
}

impl LivePage {
    pub fn open(page: Page) -> Result<Self> {
        Self::open_with(page, Names::Game)
    }

    pub fn open_with(page: Page, names: Names) -> Result<Self> {
        let name = page.mapping_name_for(names);
        let map = SharedMapping::open_read(name, page.size()).with_context(|| {
            format!("cannot open {name} (is the game running and past the main menu?)")
        })?;
        Ok(Self { page, map })
    }

    /// Current packet id, if the page has one.
    pub fn packet_id(&self) -> Option<i32> {
        self.page.packet_id_offset().map(|o| self.map.read_i32(o))
    }

    /// Copy into `buf`, retrying (up to [`MAX_RETRIES`]) while the packet id
    /// changes during the copy.
    pub fn read_into(&self, buf: &mut [u8]) -> CopyOutcome {
        match self.page.packet_id_offset() {
            Some(off) => self.map.copy_consistent(off, buf, MAX_RETRIES),
            None => {
                self.map.copy_to(buf);
                CopyOutcome {
                    torn: 0,
                    clean: true,
                }
            }
        }
    }

    /// Fresh copy of the page and whether it may still be torn.
    pub fn read(&self) -> (Vec<u8>, bool) {
        let mut buf = vec![0u8; self.page.size()];
        let outcome = self.read_into(&mut buf);
        (buf, !outcome.clean)
    }
}

/// How many times a torn copy is retried before giving up.
pub const MAX_RETRIES: u32 = 2;
