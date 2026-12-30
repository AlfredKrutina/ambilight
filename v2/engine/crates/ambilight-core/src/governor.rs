use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GovernorMode {
    Full,
    Balanced,
    Eco,
}

#[derive(Clone, Debug, Default)]
pub struct GovernorSample {
    pub engine_cpu_pct: f32,
    pub engine_ram_mb: f32,
    pub capture_ms: f32,
    pub dropped_frames: u32,
    pub pc_cpu_pct: f32,
    pub on_battery: bool,
}

pub struct Governor {
    mode: GovernorMode,
    forced: Option<GovernorMode>,
}

impl Default for Governor {
    fn default() -> Self {
        Self {
            mode: GovernorMode::Balanced,
            forced: None,
        }
    }
}

impl Governor {
    pub fn force(&mut self, mode: Option<GovernorMode>) {
        self.forced = mode;
        if let Some(m) = mode {
            self.mode = m;
        }
    }

    pub fn mode(&self) -> GovernorMode {
        self.forced.unwrap_or(self.mode)
    }

    pub fn target_hz(&self) -> u32 {
        match self.mode() {
            GovernorMode::Full => 40,
            GovernorMode::Balanced => 36,
            GovernorMode::Eco => 20,
        }
    }

    pub fn edge_bands_only(&self) -> bool {
        matches!(self.mode(), GovernorMode::Eco)
    }

    pub fn update(&mut self, s: &GovernorSample) -> GovernorMode {
        if self.forced.is_some() {
            return self.mode();
        }
        let stressed = s.engine_cpu_pct > 18.0
            || s.pc_cpu_pct > 85.0
            || s.capture_ms > 12.0
            || s.dropped_frames > 8
            || s.on_battery
            || s.engine_ram_mb > 250.0;
        let easy = s.engine_cpu_pct < 8.0
            && s.pc_cpu_pct < 55.0
            && s.capture_ms < 6.0
            && s.dropped_frames == 0
            && !s.on_battery;
        self.mode = if stressed {
            GovernorMode::Eco
        } else if easy {
            GovernorMode::Full
        } else {
            GovernorMode::Balanced
        };
        self.mode
    }
}
