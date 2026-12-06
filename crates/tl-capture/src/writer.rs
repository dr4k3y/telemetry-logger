//! Writer thread: turns blocks into chunks and manages recording files.

use std::fs::{self, File};
use std::io::{self, BufWriter};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender};
use std::thread::{self, JoinHandle};

use tl_format::{EXTENSION, Event, Header, PageInfo, Writer};

use crate::AfterFinish;
use crate::block::FrameBlock;
use crate::output::{NameFields, OutputConfig, ResolvedDir, render_name, unique_path};
use crate::session::StopReason;
use crate::status::SharedStatus;

/// Messages from the sampler (and the UI) to the writer, processed in order.
pub(crate) enum Msg {
    Begin(Box<SessionStart>),
    Frames(FrameBlock),
    Event(Event),
    End(Box<SessionEnd>),
    SetOutput(Box<OutputConfig>),
    Shutdown,
}

pub(crate) struct SessionStart {
    pub game: &'static str,
    pub pages: Vec<PageInfo>,
    pub meta: Vec<(String, String)>,
    pub qpc_frequency: u64,
    pub start_qpc: i64,
    pub start_unix_ms: i64,
}

pub(crate) struct SessionEnd {
    pub reason: StopReason,
    pub stats: Vec<(String, String)>,
}

const WRITE_BUFFER: usize = 256 * 1024;

struct OpenFile {
    writer: Writer<BufWriter<File>>,
    part_path: PathBuf,
    final_path: PathBuf,
}

impl OpenFile {
    fn create(
        output: &OutputConfig,
        start: &SessionStart,
        zstd_level: i32,
    ) -> io::Result<(Self, ResolvedDir)> {
        let resolved = output.resolve_dir(start.game)?;
        let t = tl_win::time::local_time();
        let date = format!("{:04}-{:02}-{:02}", t.year, t.month, t.day);
        let time = format!("{:02}{:02}{:02}", t.hour, t.minute, t.second);
        let meta = |key: &str| {
            start
                .meta
                .iter()
                .find(|(k, _)| k == key)
                .map_or("", |(_, v)| v.as_str())
        };
        let name = render_name(
            &output.file_name_template,
            &NameFields {
                date: &date,
                time: &time,
                game: start.game,
                car: meta(tl_format::meta::CAR),
                track: meta(tl_format::meta::TRACK),
            },
        );
        let final_path = unique_path(&resolved.dir, &name, EXTENSION);
        let part_path = final_path.with_extension("tlr.part");

        let file = File::create_new(&part_path)?;
        let header = Header {
            qpc_frequency: start.qpc_frequency,
            start_qpc: start.start_qpc,
            start_unix_ms: start.start_unix_ms,
            pages: start.pages.clone(),
            meta: start.meta.clone(),
        };
        let writer = match Writer::new(
            BufWriter::with_capacity(WRITE_BUFFER, file),
            &header,
            zstd_level,
        ) {
            Ok(w) => w,
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                return Err(io::Error::other(e));
            }
        };
        Ok((
            Self {
                writer,
                part_path,
                final_path,
            },
            resolved,
        ))
    }

    fn write_block(&mut self, block: &FrameBlock) -> tl_format::Result<()> {
        self.writer
            .write_frames(block.page, &block.timestamps, &block.data)?;
        // One flush per chunk (~once per second per page): bounded data loss
        // on a crash, very few system calls.
        self.writer.flush()?;
        Ok(())
    }

    fn write_event(&mut self, event: Event) -> tl_format::Result<()> {
        self.writer.write_events(&[event])?;
        self.writer.flush()?;
        Ok(())
    }

    /// Write the End chunk, sync and rename `.tlr.part` to `.tlr`.
    fn finish(self, end: &SessionEnd) -> io::Result<PathBuf> {
        let mut stats = end.stats.clone();
        stats.push(("stop_reason".into(), end.reason.as_str().into()));
        let buffered = self.writer.finish(&stats).map_err(io::Error::other)?;
        let file = buffered.into_inner().map_err(|e| e.into_error())?;
        file.sync_data()?;
        drop(file);
        fs::rename(&self.part_path, &self.final_path)?;
        Ok(self.final_path)
    }
}

pub(crate) fn run(
    rx: Receiver<Msg>,
    pool: SyncSender<FrameBlock>,
    status: SharedStatus,
    output: OutputConfig,
    zstd_level: i32,
    after_finish: Option<AfterFinish>,
    game: &'static str,
) {
    // Compression and disk I/O must never compete with the game.
    let _ = tl_win::thread::set_background_mode(true);
    let _ = tl_win::thread::set_eco_qos(true);

    let mut worker = Worker {
        file: None,
        status,
        pool,
        output,
        zstd_level,
        after_finish,
        game,
        post: Vec::new(),
    };
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Begin(start) => worker.begin(&start),
            Msg::Frames(block) => worker.frames(block),
            Msg::Event(event) => worker.event(event),
            Msg::End(end) => worker.end(&end),
            Msg::SetOutput(cfg) => worker.output = *cfg,
            Msg::Shutdown => break,
        }
    }
    if let Some(f) = worker.file.take() {
        worker.finish(f, &interrupted());
    }
    // Wait for post-processing, so the logger never exits mid-rewrite.
    for handle in worker.post.drain(..) {
        let _ = handle.join();
    }
}

/// Writer state: the open recording (if any) and what it needs to open the next one.
struct Worker {
    file: Option<OpenFile>,
    status: SharedStatus,
    pool: SyncSender<FrameBlock>,
    output: OutputConfig,
    zstd_level: i32,
    after_finish: Option<AfterFinish>,
    game: &'static str,
    /// Post-processing threads still possibly running.
    post: Vec<JoinHandle<()>>,
}

impl Worker {
    fn begin(&mut self, start: &SessionStart) {
        if let Some(f) = self.file.take() {
            self.finish(f, &interrupted());
        }
        match OpenFile::create(&self.output, start, self.zstd_level) {
            Ok((f, resolved)) => {
                let warning = describe(&resolved);
                self.status.update(|s| {
                    s.current_file = Some(f.part_path.clone());
                    s.output_dir = Some(resolved.dir.clone());
                    s.warning = warning;
                    s.error = None;
                    s.bytes_written = f.writer.bytes_written();
                    s.frames_written = 0;
                    s.dropped_frames = 0;
                });
                self.file = Some(f);
            }
            Err(e) => self
                .status
                .update(|s| s.error = Some(format!("cannot create recording: {e}"))),
        }
    }

    fn frames(&mut self, block: FrameBlock) {
        if let Some(f) = &mut self.file {
            match f.write_block(&block) {
                Ok(()) => {
                    let bytes = f.writer.bytes_written();
                    let n = block.len() as u64;
                    self.status.update_quiet(|s| {
                        s.bytes_written = bytes;
                        s.frames_written += n;
                    });
                }
                Err(e) => {
                    // Keep the .part file: everything written so far is readable.
                    self.status.update(|s| {
                        s.error = Some(format!("write failed, recording stopped: {e}"));
                        s.current_file = None;
                    });
                    self.file = None;
                }
            }
        }
        // Capacity equals the pool size, so this never fails while the sampler lives.
        let _ = self.pool.try_send(block);
    }

    fn event(&mut self, event: Event) {
        if let Some(f) = &mut self.file
            && let Err(e) = f.write_event(event)
        {
            self.status
                .update(|s| s.error = Some(format!("write failed: {e}")));
        }
    }

    fn end(&mut self, end: &SessionEnd) {
        if let Some(f) = self.file.take() {
            self.finish(f, end);
        }
    }

    fn finish(&mut self, f: OpenFile, end: &SessionEnd) {
        match f.finish(end) {
            Ok(path) => {
                if let Some(hook) = self.after_finish {
                    self.post_process(hook, path.clone());
                }
                self.status.update(|s| {
                    s.last_file = Some(path);
                    s.current_file = None;
                });
            }
            Err(e) => self.status.update(|s| {
                s.error = Some(format!("cannot finalize recording: {e}"));
                s.current_file = None;
            }),
        }
    }

    /// Run the hook on its own thread, so the writer never waits for it
    /// (a slow writer makes the sampler drop frames). The thread is started
    /// in background mode, like the writer. If it cannot be started, the
    /// hook is skipped: the recording is saved either way.
    fn post_process(&mut self, hook: AfterFinish, path: PathBuf) {
        // Drop the handles of finished threads, so the list does not grow.
        self.post.retain(|h| !h.is_finished());
        let zstd_level = self.zstd_level;
        let spawned = thread::Builder::new()
            .name(format!("tl-postprocess-{}", self.game))
            .spawn(move || {
                // Never raise priority; this only lowers it.
                let _ = tl_win::thread::set_background_mode(true);
                let _ = tl_win::thread::set_eco_qos(true);
                hook(&path, zstd_level);
            });
        if let Ok(handle) = spawned {
            self.post.push(handle);
        }
    }
}

fn interrupted() -> SessionEnd {
    SessionEnd {
        reason: StopReason::Shutdown,
        stats: Vec::new(),
    }
}

fn describe(r: &ResolvedDir) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(reason) = &r.fallback_reason {
        parts.push(format!(
            "output folder unavailable ({reason}), using {}",
            r.dir.display()
        ));
    }
    if let Some(free) = r.low_space {
        parts.push(format!("low disk space: {} MB free", free / (1024 * 1024)));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}
