//! Rebuilding the HUD at most 120 times a second: at 2000 fps the HUD is laid out and painted
//! again every half millisecond, with the CPU caches cold from the world render in between, and
//! the batch it makes is the same each time.
use super::{Game, Screen};
use horizon_client::hud::HudBatch;
use std::time::{Duration, Instant};

/// The longest a HUD batch stands in for a fresh one.
const REBUILD_INTERVAL: Duration = Duration::from_micros(8_333);

/// What a built batch held, to tell it from one a frame has since changed.
struct Built {
    at: Instant,
    size: [u32; 2],
    vertices: usize,
    blends: usize,
}

/// When the last HUD was built, and how long frames are taking.
#[derive(Default)]
pub(super) struct HudThrottle {
    built: Option<Built>,
    last_request: Option<Instant>,
}

impl HudThrottle {
    /// Whether the batch built at the last `built` may stand in for this frame's. Called once a
    /// frame. A frame reuses it only when the next frame would still come in time to rebuild: a
    /// display running at 144 fps or less rebuilds every frame, as before, and a HUD is never
    /// more than one interval old.
    fn may_reuse(&mut self, now: Instant, size: [u32; 2], held: &HudBatch) -> bool {
        let frame = self
            .last_request
            .replace(now)
            .map(|last| now.saturating_duration_since(last));
        let (Some(built), Some(frame)) = (&self.built, frame) else {
            return false;
        };
        built.size == size
            && built.vertices == held.vertices.len()
            && built.blends == held.blends.len()
            && now.saturating_duration_since(built.at) + frame <= REBUILD_INTERVAL
    }
}

impl Game<'_> {
    /// `hud` is the batch of the last frame. Reuses it when the frame may, leaving only what
    /// this frame adds (the patches below it are drained again).
    pub(super) fn reuse_hud(&mut self, hud: &mut HudBatch, size: [u32; 2]) -> bool {
        let reusable = self.hud_reusable();
        let reuse =
            self.hud_throttle.may_reuse(Instant::now(), size, hud) && reusable && self.frame_drawn;
        if reuse {
            // Uploaded with the frame that built them.
            hud.patches.clear();
        }
        reuse
    }

    /// Records that `hud` was just built.
    pub(super) fn hud_built(&mut self, hud: &HudBatch, size: [u32; 2]) {
        self.hud_throttle.built = self.hud_reusable().then(|| Built {
            at: Instant::now(),
            size,
            vertices: hud.vertices.len(),
            blends: hud.blends.len(),
        });
    }

    /// Whether the HUD may be held over: playing in a world with nothing in front of it, no
    /// capture taking its frames, and no mod drawing into it each frame.
    fn hud_reusable(&self) -> bool {
        use mod_api::{__private::listened, HookId};
        self.screen == Screen::Playing
            && self.title.is_none()
            && self.player.is_some()
            && !self.dialog_open()
            && !self.remote_screen_up()
            && self.server_packs.prompt.is_none()
            && self.code_of_conduct.is_none()
            && self.command_prompt.is_none()
            && self.link_prompt.is_none()
            && self.book.is_none()
            && self.sign_edit.is_none()
            && self.screenshot_sequence.is_none()
            && self.export.is_none()
            && !horizon_client::gui_layers::order().has_mod_layers()
            && ![
                HookId::GuiLayerPre,
                HookId::GuiLayerDraw,
                HookId::GuiLayerPost,
                HookId::GuiRenderPost,
                HookId::RenderGuiPre,
                HookId::RenderGuiPost,
            ]
            .into_iter()
            .any(listened)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throttle that built at `start`, then was asked for frames `frame` apart for a second:
    /// how often each frame rebuilt, and the longest the batch stood.
    fn run(frame: Duration) -> (usize, Duration) {
        let held = HudBatch::scratch([4, 4]);
        let start = Instant::now();
        let mut throttle = HudThrottle::default();
        let (mut rebuilds, mut oldest, mut built_at) = (0, Duration::ZERO, start);
        let mut now = start;
        throttle.may_reuse(now, [4, 4], &held);
        throttle.built = Some(Built {
            at: now,
            size: [4, 4],
            vertices: held.vertices.len(),
            blends: held.blends.len(),
        });
        while now < start + Duration::from_secs(1) {
            now += frame;
            oldest = oldest.max(now - built_at);
            if !throttle.may_reuse(now, [4, 4], &held) {
                rebuilds += 1;
                built_at = now;
                throttle.built = Some(Built {
                    at: now,
                    size: [4, 4],
                    vertices: held.vertices.len(),
                    blends: held.blends.len(),
                });
            }
        }
        (rebuilds, oldest)
    }

    #[test]
    fn two_thousand_fps_rebuilds_the_hud_about_120_times_a_second() {
        let (rebuilds, oldest) = run(Duration::from_micros(500));
        assert!((110..=130).contains(&rebuilds), "{rebuilds} rebuilds");
        assert!(oldest <= Duration::from_micros(8_400), "{oldest:?} old");
    }

    #[test]
    fn a_144_fps_display_rebuilds_the_hud_every_frame() {
        let (rebuilds, _) = run(Duration::from_micros(6_944));
        assert_eq!(rebuilds, 1_000_000_usize.div_ceil(6_944));
    }

    #[test]
    fn a_new_size_rebuilds_the_hud() {
        let held = HudBatch::scratch([4, 4]);
        let now = Instant::now();
        let mut throttle = HudThrottle::default();
        throttle.may_reuse(now, [4, 4], &held);
        throttle.built = Some(Built {
            at: now,
            size: [4, 4],
            vertices: 0,
            blends: 0,
        });
        let next = now + Duration::from_micros(500);
        assert!(!throttle.may_reuse(next, [8, 8], &held));
    }
}
