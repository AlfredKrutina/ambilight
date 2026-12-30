use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityMode {
    Gaming,
    Movie,
    Music,
    Desktop,
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenProfile {
    Neutral,
    Gaming,
    Cinema,
}

impl ScreenProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Neutral => "neutral",
            Self::Gaming => "gaming",
            Self::Cinema => "cinema",
        }
    }

    pub fn from_activity(mode: ActivityMode) -> Self {
        match mode {
            ActivityMode::Gaming => Self::Gaming,
            ActivityMode::Movie => Self::Cinema,
            _ => Self::Neutral,
        }
    }

    pub fn target_hz(self, governor_hz: u32) -> u32 {
        match self {
            Self::Gaming => governor_hz.clamp(45, 60),
            Self::Cinema | Self::Neutral => governor_hz.clamp(24, 30),
        }
    }

    /// Engine-side EMA time constant. Gaming is raw (0).
    pub fn ema_ms(self) -> u32 {
        match self {
            Self::Gaming => 0,
            Self::Neutral => 50,
            Self::Cinema => 130,
        }
    }

    pub fn crop_letterbox(self) -> bool {
        matches!(self, Self::Cinema)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DetectorInput {
    pub fullscreen: bool,
    pub d3d_exclusive: bool,
    pub smtc_playing: bool,
    pub smtc_video: bool,
    pub wasapi_peak: f32,
    pub locked_or_sleep: bool,
    pub display_off: bool,
    pub source_screen: bool,
    pub allow_auto_music: bool,
    pub now_ms: u64,
}

/// Hysteresis so brief alt-tabs do not flap modes. Cinema is held 8 s.
pub struct ActivityDetector {
    current: ActivityMode,
    pending: ActivityMode,
    pending_since_ms: u64,
    hold_ms: u64,
    cinema_hold_ms: u64,
    manual: Option<ActivityMode>,
}

impl Default for ActivityDetector {
    fn default() -> Self {
        Self {
            current: ActivityMode::Desktop,
            pending: ActivityMode::Desktop,
            pending_since_ms: 0,
            hold_ms: 6500,
            cinema_hold_ms: 8000,
            manual: None,
        }
    }
}

impl ActivityDetector {
    pub fn with_hold_ms(hold_ms: u64) -> Self {
        Self {
            hold_ms,
            ..Self::default()
        }
    }

    pub fn set_manual(&mut self, mode: Option<ActivityMode>) {
        self.manual = mode;
        if let Some(m) = mode {
            self.current = m;
            self.pending = m;
        } else if self.current == ActivityMode::Idle {
            self.current = ActivityMode::Desktop;
            self.pending = ActivityMode::Desktop;
        }
    }

    pub fn auto_paused(&self) -> bool {
        self.manual.is_some()
    }

    pub fn current(&self) -> ActivityMode {
        self.manual.unwrap_or(self.current)
    }

    pub fn screen_profile(&self) -> ScreenProfile {
        ScreenProfile::from_activity(self.current())
    }

    fn classify(input: &DetectorInput) -> ActivityMode {
        if input.locked_or_sleep || input.display_off {
            return ActivityMode::Idle;
        }
        if input.source_screen {
            if input.d3d_exclusive || (input.fullscreen && !input.smtc_video && !input.smtc_playing)
            {
                return ActivityMode::Gaming;
            }
            // YouTube/Netflix often report SMTC as Music. Screen source stays Cinema.
            if input.smtc_video || input.smtc_playing || (input.fullscreen && input.wasapi_peak > 0.02)
            {
                return ActivityMode::Movie;
            }
            return ActivityMode::Desktop;
        }
        if input.d3d_exclusive || (input.fullscreen && !input.smtc_video) {
            return ActivityMode::Gaming;
        }
        if input.smtc_video || (input.fullscreen && input.smtc_playing) {
            return ActivityMode::Movie;
        }
        if input.allow_auto_music
            && input.smtc_playing
            && input.wasapi_peak > 0.02
            && !input.fullscreen
            && !input.smtc_video
        {
            return ActivityMode::Music;
        }
        ActivityMode::Desktop
    }

    fn hold_for(&self, from: ActivityMode, to: ActivityMode) -> u64 {
        if from == ActivityMode::Movie && to != ActivityMode::Movie && to != ActivityMode::Idle {
            self.cinema_hold_ms
        } else {
            self.hold_ms
        }
    }

    pub fn update(&mut self, input: &DetectorInput) -> ActivityMode {
        if input.locked_or_sleep || input.display_off {
            self.current = ActivityMode::Idle;
            self.pending = ActivityMode::Idle;
            return self.current();
        }
        if self.manual.is_some() {
            return self.current();
        }
        let mut want = Self::classify(input);
        if input.source_screen && (want == ActivityMode::Music || want == ActivityMode::Idle) {
            want = ActivityMode::Desktop;
        }
        if want == self.current {
            self.pending = want;
            return self.current;
        }
        if want != self.pending {
            self.pending = want;
            self.pending_since_ms = input.now_ms;
            return self.current;
        }
        if input.now_ms.saturating_sub(self.pending_since_ms) >= self.hold_for(self.current, want) {
            self.current = want;
        }
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen_youtube(now_ms: u64) -> DetectorInput {
        DetectorInput {
            smtc_playing: true,
            smtc_video: false,
            wasapi_peak: 0.3,
            source_screen: true,
            now_ms,
            ..Default::default()
        }
    }

    #[test]
    fn youtube_with_sound_is_cinema_not_music() {
        let mut d = ActivityDetector::with_hold_ms(100);
        let mut input = screen_youtube(0);
        assert_eq!(d.update(&input), ActivityMode::Desktop);
        input.now_ms = 200;
        assert_eq!(d.update(&input), ActivityMode::Movie);
        assert_eq!(d.screen_profile(), ScreenProfile::Cinema);
        assert_ne!(d.current(), ActivityMode::Music);
    }

    #[test]
    fn screen_source_never_goes_music_or_idle_on_pause() {
        let mut d = ActivityDetector::with_hold_ms(100);
        let mut input = screen_youtube(0);
        let _ = d.update(&input);
        input.now_ms = 200;
        assert_eq!(d.update(&input), ActivityMode::Movie);
        input.smtc_playing = false;
        input.wasapi_peak = 0.0;
        input.now_ms = 300;
        assert_eq!(d.update(&input), ActivityMode::Movie);
        input.now_ms = 9000;
        assert_eq!(d.update(&input), ActivityMode::Desktop);
        assert_ne!(d.current(), ActivityMode::Idle);
        assert_ne!(d.current(), ActivityMode::Music);
    }

    #[test]
    fn mouse_or_vscode_holds_cinema_then_neutral() {
        let mut d = ActivityDetector::with_hold_ms(100);
        let mut input = screen_youtube(0);
        let _ = d.update(&input);
        input.now_ms = 200;
        assert_eq!(d.update(&input), ActivityMode::Movie);
        input.smtc_playing = false;
        input.smtc_video = false;
        input.now_ms = 4000;
        assert_eq!(d.update(&input), ActivityMode::Movie);
        input.now_ms = 13000;
        assert_eq!(d.update(&input), ActivityMode::Desktop);
    }

    #[test]
    fn gaming_profile_ema_is_zero() {
        assert_eq!(ScreenProfile::Gaming.ema_ms(), 0);
        assert!(ScreenProfile::Cinema.ema_ms() >= 100);
        assert!(ScreenProfile::Neutral.ema_ms() >= 45);
    }

    #[test]
    fn lock_is_the_only_auto_idle() {
        let mut d = ActivityDetector::default();
        let input = DetectorInput {
            locked_or_sleep: true,
            source_screen: true,
            now_ms: 10,
            ..Default::default()
        };
        assert_eq!(d.update(&input), ActivityMode::Idle);
    }
}
