//! Coalesce camera motion against a fixed cadence. Edits and surface damage
//! are not animation: present them on the next paint, regardless of the limit.
use std::time::{Duration, Instant};

use super::Camera;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Paint {
    Idle,
    Wait,
    Draw,
}

#[derive(Default)]
pub(super) struct Frames {
    pub(super) displayed: Option<Camera>,
    pub(super) surface_error: Option<wgpu::SurfaceError>,
    damaged: bool,
    next: Option<Instant>,
}

impl Frames {
    pub(super) fn invalidate(&mut self) {
        self.damaged = true;
    }

    pub(super) fn reset_limit(&mut self) {
        self.next = None;
    }

    pub(super) fn due(&self, now: Instant) -> bool {
        // Allow sub-millisecond jitter around a vsync boundary.
        self.next
            .is_none_or(|next| next <= now + Duration::from_micros(500))
    }

    pub(super) fn paint(&self, camera: &Camera, now: Instant) -> Paint {
        if self.damaged || self.displayed.is_none() {
            Paint::Draw
        } else if self.displayed.as_ref() == Some(camera) {
            Paint::Idle
        } else if self.due(now) {
            Paint::Draw
        } else {
            Paint::Wait
        }
    }

    pub(super) fn presented(&mut self, camera: Camera, start: Instant, fps: u32) {
        self.displayed = Some(camera);
        self.surface_error = None;
        self.damaged = false;
        self.next = if fps == 0 {
            None
        } else {
            let period = Duration::from_secs_f64(1.0 / f64::from(fps));
            // Advance the original timeline, not the rounded display tick. A
            // 144 Hz display needs a mixture of 2 and 3 ticks to produce 60 Hz.
            let base = self
                .next
                .filter(|&due| due <= start + Duration::from_micros(500) && start < due + period)
                .unwrap_or(start);
            Some(base + period)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera {
            position: [0.; 3],
            yaw: 0.,
            pitch: 0.,
            speed: 1.,
        }
    }

    #[test]
    fn idle_paints_stop_and_damage_bypasses_the_motion_deadline() {
        let mut frames = Frames::default();
        let start = Instant::now();
        let mut pose = camera();
        assert_eq!(frames.paint(&pose, start), Paint::Draw);
        frames.presented(pose, start, 60);
        assert_eq!(
            frames.paint(&pose, start + Duration::from_secs(1)),
            Paint::Idle
        );
        pose.yaw += 0.1;
        assert_eq!(frames.paint(&pose, start), Paint::Wait);
        assert_eq!(frames.displayed.as_ref().unwrap().yaw, 0.);
        frames.invalidate();
        assert_eq!(frames.paint(&pose, start), Paint::Draw);
        frames.presented(pose, start, 60);
        assert_eq!(frames.paint(&pose, start), Paint::Idle);
    }

    #[test]
    fn camera_cadence_tracks_the_limit_without_drifting_or_bursting_after_a_pause() {
        let start = Instant::now();
        for hz in [60, 120, 144, 165, 240] {
            for fps in [0, 30, 60, 120] {
                let mut frames = Frames::default();
                let mut pose = camera();
                let mut draws = 0;
                for tick in 0..hz {
                    let time = start + Duration::from_secs_f64(tick as f64 / hz as f64);
                    pose.yaw += 0.01;
                    if frames.paint(&pose, time) == Paint::Draw {
                        frames.presented(pose, time, fps);
                        draws += 1;
                    }
                }
                assert_eq!(
                    draws,
                    if fps == 0 { hz } else { hz.min(fps) },
                    "{hz}Hz, {fps} FPS"
                );
                let resume = start + Duration::from_secs(10);
                frames.presented(pose, resume, fps);
                pose.yaw += 1.;
                assert_eq!(
                    frames.paint(&pose, resume),
                    if fps == 0 { Paint::Draw } else { Paint::Wait }
                );
            }
        }
    }
}
