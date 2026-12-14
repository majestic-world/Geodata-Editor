//! Collect a short, repeatable camera sweep on each side of the viewport transition.
use std::{path::PathBuf, time::Instant};

use super::{Camera, EditorView};

pub(super) struct FrameProbe {
    output: PathBuf,
    next: usize,
    last: Instant,
    times: [u128; 100],
}

impl FrameProbe {
    pub(super) fn requested() -> Option<Self> {
        Some(Self {
            output: std::env::var_os("GEODATA_FRAME_PROBE")?.into(),
            next: 0,
            last: Instant::now(),
            times: [0; 100],
        })
    }
}

impl<H> EditorView<H> {
    pub(super) fn sweep(&mut self, viewport: super::Viewport) {
        if !self.session.loaded || self.loading.is_busy() {
            return;
        }
        let Some(probe) = self.probe.as_mut() else {
            return;
        };
        let now = Instant::now();
        let frame = probe.next % 130;
        let textured = probe.next >= 130;
        let mut camera = Camera::for_bounds(self.preview.source_map.bounds);
        camera.yaw += (frame as f32 - 65.0) * 0.0005;
        self.preview.camera = camera;
        if frame >= 30 {
            probe.times[frame - 30] = (now - probe.last).as_micros();
        }
        probe.last = now;
        probe.next += 1;
        if frame != 129 {
            return;
        }
        probe.times.sort_unstable();
        let report = format!(
            "{}x{} textured={} median={}us p95={}us\n",
            viewport.width(),
            viewport.height(),
            textured,
            probe.times[49],
            probe.times[94]
        );
        if !textured {
            std::fs::write(&probe.output, report).unwrap();
            self.session.ui.textured_view = true;
            self.enable_textured_view();
        } else {
            let mut result = std::fs::read_to_string(&probe.output).unwrap();
            if self.textured_scene.is_some() {
                result.push_str(&report);
            } else {
                result.push_str(&self.session.ui.status);
            }
            std::fs::write(&probe.output, result).unwrap();
            self.probe = None;
            self.preview.camera.reset(self.preview.source_map.bounds);
        }
    }
}
