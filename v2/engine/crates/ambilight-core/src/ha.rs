use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HomeState {
    pub power: bool,
    pub bri: u8,
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Default for HomeState {
    fn default() -> Self {
        Self {
            power: true,
            bri: 40,
            r: 255,
            g: 180,
            b: 50,
        }
    }
}

impl HomeState {
    pub fn off() -> Self {
        Self {
            power: false,
            bri: 0,
            r: 0,
            g: 0,
            b: 0,
        }
    }
}

/// PC ↔ HA handoff. Sleep must not overwrite `last_home_state`.
#[derive(Clone, Debug)]
pub struct HaHandoff {
    pub last_home_state: HomeState,
    pub last_ha_state: HomeState,
    pub manual_override: bool,
    pub online: bool,
    sleeping: bool,
    saved_power: bool,
    saved_bri: u8,
    have_state: bool,
}

impl Default for HaHandoff {
    fn default() -> Self {
        Self {
            last_home_state: HomeState::default(),
            last_ha_state: HomeState::default(),
            manual_override: false,
            online: false,
            sleeping: false,
            saved_power: true,
            saved_bri: 40,
            have_state: false,
        }
    }
}

impl HaHandoff {
    pub fn mark_online(&mut self) {
        self.online = true;
    }

    pub fn mark_offline(&mut self) {
        self.online = false;
    }

    /// Lamp target after PC sleep: last HA state when HA is reachable, else full OFF.
    pub fn sleep_restore_state(&self) -> HomeState {
        if self.online && self.have_state {
            if !self.last_ha_state.power || self.last_ha_state.bri == 0 {
                HomeState::off()
            } else {
                self.last_ha_state.clone()
            }
        } else {
            HomeState::off()
        }
    }

    pub fn begin_sleep(&mut self, power: bool, bri: u8) {
        if !self.sleeping {
            self.saved_power = power;
            self.saved_bri = bri.min(100);
        }
        self.sleeping = true;
    }

    pub fn saved_engine_power(&self) -> (bool, u8) {
        (self.saved_power, self.saved_bri)
    }

    pub fn apply_ha_command(&mut self, st: HomeState) {
        self.have_state = true;
        self.last_ha_state = st.clone();
        if self.sleeping || self.manual_override {
            return;
        }
        if !st.power {
            self.last_home_state.power = false;
            return;
        }
        self.last_home_state = st;
    }

    pub fn set_manual_override(&mut self, on: bool) {
        self.manual_override = on;
    }

    pub fn on_pc_sleep(&mut self) {
        self.sleeping = true;
    }

    pub fn on_pc_wake(&mut self) -> HomeState {
        self.sleeping = false;
        self.last_ha_state.clone()
    }

    pub fn sleeping(&self) -> bool {
        self.sleeping
    }
}
