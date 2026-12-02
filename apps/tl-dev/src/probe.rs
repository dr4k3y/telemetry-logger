//! `tl-dev probe`: measure how often ACR updates each page and how expensive
//! and reliable reading it is. The numbers drive the logger's polling period.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::Result;
use tl_acr::{Graphics, Page, Physics, kelvin_to_celsius, wstr};
use tl_win::time::qpc_to_us;
use tl_win::{HiResTimer, qpc_frequency, qpc_now};
use zerocopy::FromBytes;

use crate::pages::LivePage;

pub fn run(seconds: u64, poll_us: u64) -> Result<()> {
    let phys = LivePage::open(Page::Physics)?;
    let gfx = LivePage::open(Page::Graphics)?;
    let stat = LivePage::open(Page::Static)?;

    let timer = HiResTimer::new()?;
    println!(
        "timer: {} resolution, polling every {poll_us} us for {seconds} s\n",
        if timer.is_high_resolution() {
            "high"
        } else {
            "LOW (fallback)"
        }
    );

    let (sbuf, _) = stat.read();
    if sbuf.iter().all(|&b| b == 0) {
        println!("static page: all zeros (menu / not on a stage yet)");
    } else {
        let s = tl_acr::Static::read_from_bytes(&sbuf).expect("size checked");
        println!(
            "static page: car {:?}, track {:?}, sm {:?}, ac {:?}",
            wstr(&s.car_model),
            wstr(&s.track),
            wstr(&s.sm_version),
            wstr(&s.ac_version)
        );
    }

    let mut pstats = PageStats::new(Page::Physics);
    let mut gstats = PageStats::new(Page::Graphics);
    let mut pbuf = vec![0u8; Page::Physics.size()];
    let mut gbuf = vec![0u8; Page::Graphics.size()];

    let freq = qpc_frequency();
    let start = qpc_now();
    let end = start + seconds as i64 * freq;
    let mut next_report = start + freq;
    let poll = Duration::from_micros(poll_us);

    loop {
        timer.sleep(poll)?;
        let now = qpc_now();
        pstats.poll(&phys, &mut pbuf, now);
        gstats.poll(&gfx, &mut gbuf, now);

        if now >= next_report {
            let secs = (now - start) / freq;
            let (sbuf, _) = stat.read();
            let stage_loaded = sbuf.iter().any(|&b| b != 0);
            report_line(secs, &pstats, &gstats, &pbuf, &gbuf, stage_loaded);
            pstats.window_changes = 0;
            gstats.window_changes = 0;
            next_report += freq;
        }
        if now >= end {
            break;
        }
    }

    let elapsed_s = (qpc_now() - start) as f64 / freq as f64;
    println!();
    pstats.summary(elapsed_s);
    gstats.summary(elapsed_s);
    Ok(())
}

fn report_line(
    secs: i64,
    p: &PageStats,
    g: &PageStats,
    pbuf: &[u8],
    gbuf: &[u8],
    stage_loaded: bool,
) {
    let ph = Physics::read_from_bytes(pbuf).expect("size checked");
    let gr = Graphics::read_from_bytes(gbuf).expect("size checked");
    let gear = match ph.gear {
        0 => "R".to_string(),
        1 => "N".to_string(),
        n => (n - 1).to_string(),
    };
    println!(
        "t={secs:>4}s {} st={:<3} | phys {:>4}/s gfx {:>4}/s | {:>6.1} km/h gear {:>2} rpm {:>5} | water {:>5.1}C tyreFL {:>5.1}C brakeFL {:>5.1}C | time {:>10} dist {:>7.0}m",
        if stage_loaded { "stage " } else { "EMPTY " },
        gr.status,
        p.window_changes,
        g.window_changes,
        ph.speed_kmh,
        gear,
        ph.rpms,
        kelvin_to_celsius(ph.water_temp),
        kelvin_to_celsius(ph.tyre_core_temperature[0]),
        kelvin_to_celsius(ph.brake_temp[0]),
        wstr(&gr.current_time),
        gr.distance_traveled,
    );
}

struct PageStats {
    page: Page,
    last_id: Option<i32>,
    last_change: i64,
    changes: u64,
    window_changes: u64,
    /// packet id delta between consecutive observed updates -> count.
    /// Deltas > 1 mean updates were missed (or the game skips ids).
    id_deltas: BTreeMap<i64, u64>,
    intervals_us: Vec<f64>,
    torn: u64,
    unclean: u64,
    copy_us_sum: f64,
    copy_us_max: f64,
}

impl PageStats {
    fn new(page: Page) -> Self {
        Self {
            page,
            last_id: None,
            last_change: 0,
            changes: 0,
            window_changes: 0,
            id_deltas: BTreeMap::new(),
            intervals_us: Vec::with_capacity(1 << 16),
            torn: 0,
            unclean: 0,
            copy_us_sum: 0.0,
            copy_us_max: 0.0,
        }
    }

    fn poll(&mut self, live: &LivePage, buf: &mut [u8], now: i64) {
        let Some(id) = live.packet_id() else { return };
        if self.last_id == Some(id) {
            return;
        }

        let t0 = qpc_now();
        let outcome = live.read_into(buf);
        let cost = qpc_to_us(qpc_now() - t0);
        self.copy_us_sum += cost;
        self.copy_us_max = self.copy_us_max.max(cost);
        self.torn += u64::from(outcome.torn);
        self.unclean += u64::from(!outcome.clean);

        let id = i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        if let Some(last) = self.last_id {
            *self
                .id_deltas
                .entry(i64::from(id.wrapping_sub(last)))
                .or_default() += 1;
            self.intervals_us.push(qpc_to_us(now - self.last_change));
        }
        self.last_id = Some(id);
        self.last_change = now;
        self.changes += 1;
        self.window_changes += 1;
    }

    fn summary(&mut self, elapsed_s: f64) {
        println!("== {} ==", self.page.name());
        if self.intervals_us.is_empty() {
            println!("  no updates observed (paused, in menu, or not ACR?)\n");
            return;
        }
        self.intervals_us.sort_by(f64::total_cmp);
        let n = self.intervals_us.len();
        let pct = |p: f64| self.intervals_us[((n - 1) as f64 * p) as usize];
        let median = pct(0.5);

        println!(
            "  updates:        {} ({:.1}/s average)",
            self.changes,
            self.changes as f64 / elapsed_s
        );
        println!(
            "  interval (us):  min {:.0}  median {:.0}  p99 {:.0}  max {:.0}",
            self.intervals_us[0],
            median,
            pct(0.99),
            self.intervals_us[n - 1]
        );
        let deltas: Vec<String> = self
            .id_deltas
            .iter()
            .take(8)
            .map(|(d, c)| format!("{d}:{c}"))
            .collect();
        println!("  packetId delta: {}", deltas.join("  "));
        println!(
            "  torn copies:    {} retried, {} still torn after {} retries",
            self.torn,
            self.unclean,
            crate::pages::MAX_RETRIES
        );
        println!(
            "  copy cost (us): avg {:.2}  max {:.2}",
            self.copy_us_sum / self.changes as f64,
            self.copy_us_max
        );
        println!(
            "  suggested poll period: ~{:.0} us (half the median interval)\n",
            median / 2.0
        );
    }
}
