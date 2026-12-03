//! Opening a recording: timelines, distance, track map and runs are built in
//! one pass; physics channels are decoded on demand (all of them for an hour
//! of driving would take >500 MB).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use tl_acr::{Channel, Graphics, Page, page_channels};
use tl_format::{ChunkKind, ChunkRef, Event, Header, Reader};

use crate::runs::{GfxSample, parse_clock, split_runs};
use crate::series::{interpolate, running_max};

/// Supported layout of ACR recordings.
const LAYOUT: &str = "acc-1.8";
/// Gap in graphics samples over which distance is not interpolated.
const MAX_INTERP_GAP_S: f64 = 0.5;

/// One run (from the start of the recording or a restart to the next restart).
#[derive(Debug, Clone)]
pub struct Run {
    pub index: usize,
    /// Recording time of the first sample.
    pub start: f64,
    /// Recording time at which the stage clock read 0 (`None`: never started).
    pub clock_zero: Option<f64>,
    /// `distance_traveled` when the clock started.
    pub dist0: f32,
    /// Highest stage clock in the run (s).
    pub stage_time: f32,
    /// Distance driven after the clock started (m), up to the finish line if finished.
    pub length: f32,
    /// Driven to the finish line (the stage clock stopped while the game kept running).
    pub finished: bool,
    /// Physics samples of this run.
    pub phys: Range<usize>,
    /// Graphics samples of this run.
    pub gfx: Range<usize>,
    /// Physics x axes: time since the clock started (s) and monotonic stage distance (m).
    pub x_time: Arc<[f64]>,
    pub x_dist: Arc<[f64]>,
}

impl Run {
    /// Time axis value of a recording time.
    pub fn time_of(&self, t: f64) -> f64 {
        t - self.clock_zero.unwrap_or(self.start)
    }
}

/// Decodes channels of one page; cheap to clone and `Send`, so loading can
/// run on a background thread.
#[derive(Clone)]
pub struct ChannelSource {
    path: PathBuf,
    page: u16,
    chunks: Arc<[ChunkRef]>,
}

impl ChannelSource {
    /// Values of `channels` for every frame of the page, in one pass.
    pub fn load(&self, channels: &[Channel]) -> Result<Vec<Vec<f32>>> {
        let mut r = Reader::open_path(&self.path)?;
        let mut out: Vec<Vec<f32>> = channels.iter().map(|_| Vec::new()).collect();
        for c in self.chunks.iter() {
            let frames = r.read_frames(c)?;
            for (ch, v) in channels.iter().zip(&mut out) {
                v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
            }
        }
        Ok(out)
    }
}

pub struct Recording {
    pub path: PathBuf,
    pub header: Header,
    /// Physics channels available for plotting.
    pub channels: Vec<Channel>,
    /// Seconds since the recording start of every physics frame.
    pub physics_t: Vec<f64>,
    /// Absolute `distance_traveled` at every physics frame.
    pub distance: Vec<f32>,
    /// Seconds since the recording start of every graphics frame.
    pub graphics_t: Vec<f64>,
    /// Car position seen from above (x, z) at every graphics frame.
    pub map: Vec<[f32; 2]>,
    pub runs: Vec<Run>,
    pub events: Vec<Event>,
    /// Why the end of the file could not be read (crash while recording).
    pub damaged_tail: Option<String>,
    pub physics: ChannelSource,
}

impl Recording {
    /// Open a recording and decode `preload` (physics channels) in the same pass.
    pub fn open(path: &Path, preload: &[Channel]) -> Result<(Self, Vec<Vec<f32>>)> {
        let mut r =
            Reader::open_path(path).with_context(|| format!("cannot open {}", path.display()))?;
        let header = r.header().clone();
        match (header.meta("game"), header.meta("layout")) {
            (Some("acr"), Some(LAYOUT)) => {}
            (game, layout) => bail!(
                "unsupported recording (game {}, layout {})",
                game.unwrap_or("?"),
                layout.unwrap_or("?")
            ),
        }
        let page_id = |page: Page| -> Result<u16> {
            let info = header
                .pages
                .iter()
                .find(|p| p.name == page.name())
                .with_context(|| format!("no {} page in the recording", page.name()))?;
            if info.size as usize != page.size() {
                bail!(
                    "{} page has {} bytes, expected {}",
                    page.name(),
                    info.size,
                    page.size()
                );
            }
            Ok(info.id)
        };
        let (phys_id, gfx_id) = (page_id(Page::Physics)?, page_id(Page::Graphics)?);

        let scan = r.scan()?;
        let mut phys_chunks = Vec::new();
        let mut physics_t = Vec::new();
        let mut preloaded: Vec<Vec<f32>> = preload.iter().map(|_| Vec::new()).collect();
        let mut gfx = Vec::new();
        let mut map = Vec::new();
        let mut events = Vec::new();

        let gfx_channels = page_channels(Page::Graphics);
        let gfx_ch = |name: &str| {
            gfx_channels
                .iter()
                .find(|c| c.name == name)
                .cloned()
                .with_context(|| format!("graphics channel {name} missing"))
        };
        let (dist_ch, x_ch, z_ch) = (
            gfx_ch("distance_traveled")?,
            gfx_ch("car_coordinates x")?,
            gfx_ch("car_coordinates z")?,
        );
        let clock = core::mem::offset_of!(Graphics, current_time);
        let clock_len = size_of::<[u16; 15]>();

        for c in &scan.chunks {
            match c.header.kind {
                ChunkKind::Frames if c.header.page == phys_id => {
                    let frames = r.read_frames(c)?;
                    physics_t.extend(frames.timestamps.iter().map(|&ts| header.seconds(ts)));
                    for (ch, v) in preload.iter().zip(&mut preloaded) {
                        v.extend((0..frames.len()).map(|i| ch.value(frames.frame(i))));
                    }
                    phys_chunks.push(*c);
                }
                ChunkKind::Frames if c.header.page == gfx_id => {
                    let frames = r.read_frames(c)?;
                    for (ts, f) in frames.iter() {
                        let units: Vec<u16> = f[clock..clock + clock_len]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|b| u16::from_le_bytes([b[0], b[1]]))
                            .collect();
                        gfx.push(GfxSample {
                            t: header.seconds(ts),
                            clock: parse_clock(&tl_acr::wstr(&units)),
                            dist: dist_ch.value(f),
                        });
                        map.push([x_ch.value(f), z_ch.value(f)]);
                    }
                }
                ChunkKind::Events => events.extend(r.read_events(c)?),
                _ => {}
            }
        }

        let graphics_t: Vec<f64> = gfx.iter().map(|g| g.t).collect();
        let gfx_dist: Vec<f32> = gfx.iter().map(|g| g.dist).collect();
        let distance = interpolate(&graphics_t, &gfx_dist, &physics_t, MAX_INTERP_GAP_S);

        let spans = split_runs(&gfx);
        let mut runs: Vec<Run> = Vec::with_capacity(spans.len());
        for (i, s) in spans.iter().enumerate() {
            let start = if i == 0 { 0.0 } else { gfx[s.gfx.start].t };
            let end = spans
                .get(i + 1)
                .map_or(f64::INFINITY, |n| gfx[n.gfx.start].t);
            let phys =
                physics_t.partition_point(|&t| t < start)..physics_t.partition_point(|&t| t < end);
            let zero = s.clock_zero.unwrap_or(start);
            let x_time: Arc<[f64]> = physics_t[phys.clone()].iter().map(|t| t - zero).collect();
            let x_dist: Arc<[f64]> = running_max(
                distance[phys.clone()]
                    .iter()
                    .map(|&d| f64::from(d - s.dist0)),
            )
            .into();
            runs.push(Run {
                index: i,
                start,
                clock_zero: s.clock_zero,
                dist0: s.dist0,
                stage_time: s.stage_time,
                length: s.length,
                finished: s.finished,
                phys,
                gfx: s.gfx.clone(),
                x_time,
                x_dist,
            });
        }

        let rec = Self {
            path: path.to_path_buf(),
            header,
            channels: page_channels(Page::Physics),
            physics_t,
            distance,
            graphics_t,
            map,
            runs,
            events,
            damaged_tail: scan.damaged_tail,
            physics: ChannelSource {
                path: path.to_path_buf(),
                page: phys_id,
                chunks: phys_chunks.into(),
            },
        };
        Ok((rec, preloaded))
    }

    pub fn car(&self) -> &str {
        self.header.meta(tl_format::meta::CAR).unwrap_or("")
    }

    pub fn track(&self) -> &str {
        self.header.meta(tl_format::meta::TRACK).unwrap_or("")
    }

    /// Recording length in seconds.
    pub fn duration(&self) -> f64 {
        self.physics_t.last().copied().unwrap_or(0.0)
    }

    /// Stage identity used to decide which recordings can be compared
    /// (`None` if the recording does not name its stage).
    pub fn stage(&self) -> Option<String> {
        stage_key(&self.header)
    }

    /// Index of a physics channel by name.
    pub fn channel_index(&self, name: &str) -> Option<usize> {
        self.channels.iter().position(|c| c.name == name)
    }
}

impl ChannelSource {
    /// Page id the channels are decoded from.
    pub fn page(&self) -> u16 {
        self.page
    }
}

/// Game and stage of a recording: runs can only be compared when both match.
fn stage_key(header: &Header) -> Option<String> {
    let track = header.meta(tl_format::meta::TRACK)?.trim();
    if track.is_empty() {
        return None;
    }
    let game = header.meta(tl_format::meta::GAME).unwrap_or("");
    Some(format!("{game}: {track}"))
}

/// Stage of the recording at `path`, read from its header only (cheap enough
/// for listing a folder).
pub fn read_stage(path: &Path) -> Option<String> {
    stage_key(Reader::open_path(path).ok()?.header())
}
