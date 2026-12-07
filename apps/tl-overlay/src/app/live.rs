//! Following the running game: the follower, the saved-reference loader, the
//! values custom widgets read, what they need and the car of the session.

use tl_analysis::CommonChannel;
use tl_live::{FollowEvent, TimingSnapshot};
use tl_settings::overlay_config::{ReferenceMode, steering_lock_in};
use tl_widgets::{CompiledWidget, Widget};

use super::{App, DRIVING_MS, driving_ms};
use crate::reference::Request;

impl App {
    /// Hands the lock of the current car from the settings table to
    /// `values`, as the fallback for games that do not publish it. Removes
    /// it when no game is followed or the car is not in the table.
    pub(super) fn refresh_steering_lock(&mut self) {
        let lock = match (self.follower.game(), &self.car) {
            (Some(game), Some(car)) => steering_lock_in(&self.steering_locks, game, car),
            _ => None,
        };
        self.values.set_fallback(CommonChannel::SteeringLock, lock);
    }

    /// Ask for the saved reference the settings and the session call for.
    pub(super) fn request_reference(&mut self) {
        let req = match self.delta.reference {
            ReferenceMode::Session => Request::None,
            ReferenceMode::File => match &self.delta.reference_file {
                Some(p) => Request::File(p.clone()),
                None => Request::None,
            },
            ReferenceMode::Folder => {
                match (self.follower.game(), self.follower.tracker().stage()) {
                    (Some(game), Some(stage)) => Request::Folder {
                        dir: self.output.recordings_dir(game),
                        stage: stage.to_string(),
                    },
                    // Until the stage is known.
                    _ => return,
                }
            }
        };
        self.loader.request(req);
    }

    pub(super) fn poll_game(&mut self) {
        let now = self.now();
        let log = &mut self.log;
        let mut session_changed = false;
        let mut exited = false;
        self.follower.poll(now, |e| match e {
            FollowEvent::Attached { game } => log.line(&format!("{game} running")),
            FollowEvent::Exited { game } => {
                log.line(&format!("{game} exited"));
                exited = true;
            }
            FollowEvent::Session { stage } => {
                log.line(&format!(
                    "session: {}",
                    stage.as_deref().unwrap_or("unknown stage")
                ));
                session_changed = true;
            }
            FollowEvent::Completed {
                time,
                reference,
                new_best,
            } => log.line(&format!(
                "run completed in {time:.3} s (reference {}){}",
                reference.map_or("none".into(), |t| format!("{t:.3} s")),
                if new_best { ", new best" } else { "" }
            )),
        });
        if exited {
            self.car = None;
        }
        if session_changed {
            self.car = self.follower.source_mut().and_then(|s| s.car());
            self.log.line(&format!(
                "car: {}",
                self.car.as_deref().unwrap_or("unknown")
            ));
            self.request_reference();
        }
        if exited || session_changed {
            self.refresh_steering_lock();
        }
    }

    /// The fastest redraw rate of the custom widgets shown for `game`.
    pub(super) fn custom_hz(&self, game: Option<&str>) -> Option<u8> {
        let game = game?;
        self.custom
            .iter()
            .filter(|c| c.widget().shows_for(game))
            .map(|c| c.widget().redraw_hz)
            .max()
    }

    /// Set up `values` for the custom widgets of `game`, unless already done.
    pub(super) fn ensure_needs(&mut self, game: &'static str) {
        if self.needs_for == Some(game) {
            return;
        }
        self.needs_for = Some(game);
        let shown: Vec<(&Widget, &CompiledWidget)> = self
            .custom
            .iter()
            .filter(|c| c.widget().shows_for(game))
            .map(|c| (c.widget(), &c.compiled))
            .collect();
        let Some(g) = tl_games::get(game).filter(|_| !shown.is_empty()) else {
            self.values.clear();
            return;
        };
        let i = match self.channels.iter().position(|(id, _)| *id == game) {
            Some(i) => i,
            None => {
                self.channels.push((game, g.decoder.live_channels()));
                self.channels.len() - 1
            }
        };
        let ms = driving_ms(
            self.delta.enabled && self.delta.shows_for(game),
            shown.iter().map(|(w, _)| w.redraw_hz).max(),
        )
        .unwrap_or(DRIVING_MS);
        self.values.set_needs(
            game,
            &self.channels[i].1,
            &|c| g.decoder.common_channel(c),
            &shown,
            1000.0 / ms as f32,
        );
        let pages: Vec<&str> = self.values.needed_pages().collect();
        self.log.line(&format!(
            "{} widget(s) for {game}, reading page(s): {}",
            shown.len(),
            if pages.is_empty() {
                "none".to_string()
            } else {
                pages.join(", ")
            }
        ));
    }

    /// Read what the custom widgets show: the sample values in edit mode and
    /// the preview, else the game's (read only while one is shown).
    pub(super) fn update_values(&mut self, now: f64) {
        let sample = self.sample_mode();
        let game = self.follower.game();
        let driving = self.follower.is_active() && self.follower.driving();

        // Custom widgets: sample values, or the game's (read only while one
        // is shown).
        if sample {
            for c in &mut self.custom {
                c.sample.set_time(now);
            }
        }
        match game {
            Some(g) => self.ensure_needs(g),
            None => {
                if self.needs_for.take().is_some() {
                    self.values.clear();
                }
            }
        }
        let live = !sample && driving && self.custom_hz(game).is_some();
        if live {
            let view = self.follower.tracker().view();
            self.values.set_timing(TimingSnapshot {
                delta: view.delta.map(|v| v as f32),
                predicted: view.predicted.map(|v| v as f32),
                run_time: self.follower.run_time().map(|v| v as f32),
                reference: view.reference.map(|(t, _)| t as f32),
            });
        }
        if live && let Some(src) = self.follower.source_mut() {
            self.values.update(src);
        }
    }
}
