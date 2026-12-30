use serde::{Deserialize, Serialize};

/// Exclusive control of lamp Home state. Higher value wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LeaseOwner {
    Ha = 1,
    Auto = 2,
    Stream = 3,
    Manual = 4,
    Wizard = 5,
}

impl LeaseOwner {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ha => "ha",
            Self::Auto => "auto",
            Self::Stream => "stream",
            Self::Manual => "manual",
            Self::Wizard => "wizard",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ha" => Some(Self::Ha),
            "auto" => Some(Self::Auto),
            "stream" => Some(Self::Stream),
            "manual" => Some(Self::Manual),
            "wizard" => Some(Self::Wizard),
            _ => None,
        }
    }

    pub fn allows(self, actor: LeaseOwner) -> bool {
        actor >= self
    }

    pub fn stream_allowed(self) -> bool {
        self != LeaseOwner::Wizard
    }

    pub fn auto_allowed(self) -> bool {
        matches!(self, LeaseOwner::Auto | LeaseOwner::Ha | LeaseOwner::Stream)
    }
}

pub const WIZARD_TIMEOUT_MS: u64 = 9000;

/// Single source of truth for who may mutate power / mode / brightness.
#[derive(Clone, Debug)]
pub struct OwnerLease {
    owner: LeaseOwner,
    epoch: u64,
    wizard_deadline_ms: u64,
    before_wizard: LeaseOwner,
}

impl Default for OwnerLease {
    fn default() -> Self {
        Self {
            owner: LeaseOwner::Auto,
            epoch: 1,
            wizard_deadline_ms: 0,
            before_wizard: LeaseOwner::Auto,
        }
    }
}

impl OwnerLease {
    pub fn active(&self) -> LeaseOwner {
        self.owner
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    fn bump(&mut self) {
        self.epoch = self.epoch.saturating_add(1);
    }

    pub fn expire_wizard(&mut self, now_ms: u64) -> bool {
        if self.owner == LeaseOwner::Wizard
            && self.wizard_deadline_ms > 0
            && now_ms >= self.wizard_deadline_ms
        {
            self.owner = self.before_wizard;
            self.wizard_deadline_ms = 0;
            self.bump();
            return true;
        }
        false
    }

    /// Wizard always wins. Lower owners cannot steal a live higher lease.
    pub fn acquire(&mut self, want: LeaseOwner, now_ms: u64) -> bool {
        self.expire_wizard(now_ms);
        if want != LeaseOwner::Wizard && want < self.owner {
            return false;
        }
        if want == LeaseOwner::Wizard && self.owner != LeaseOwner::Wizard {
            self.before_wizard = self.owner;
        }
        if self.owner != want {
            self.owner = want;
            self.bump();
        }
        if want == LeaseOwner::Wizard {
            self.wizard_deadline_ms = now_ms.saturating_add(WIZARD_TIMEOUT_MS);
        }
        true
    }

    pub fn release(&mut self, who: LeaseOwner, fallback: LeaseOwner) {
        if self.owner != who {
            return;
        }
        let next = if who == LeaseOwner::Wizard {
            self.before_wizard
        } else {
            fallback
        };
        self.owner = next;
        self.wizard_deadline_ms = 0;
        self.bump();
    }

    pub fn allows(&self, actor: LeaseOwner) -> bool {
        actor >= self.owner
    }

    pub fn stream_allowed(&self) -> bool {
        self.owner != LeaseOwner::Wizard
    }

    pub fn auto_allowed(&self) -> bool {
        matches!(self.owner, LeaseOwner::Auto | LeaseOwner::Ha | LeaseOwner::Stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wizard_blocks_stream_and_auto() {
        let mut lease = OwnerLease::default();
        assert!(lease.acquire(LeaseOwner::Wizard, 1_000));
        assert_eq!(lease.active(), LeaseOwner::Wizard);
        assert!(!lease.stream_allowed());
        assert!(!lease.auto_allowed());
        assert!(!lease.acquire(LeaseOwner::Stream, 1_100));
        assert!(!lease.acquire(LeaseOwner::Auto, 1_100));
        assert!(!lease.acquire(LeaseOwner::Manual, 1_100));
        assert_eq!(lease.active(), LeaseOwner::Wizard);
    }

    #[test]
    fn manual_pauses_auto_and_outranks_stream() {
        let mut lease = OwnerLease::default();
        assert!(lease.acquire(LeaseOwner::Manual, 10));
        assert!(!lease.auto_allowed());
        assert!(lease.stream_allowed());
        assert!(!lease.acquire(LeaseOwner::Auto, 20));
        assert!(!lease.acquire(LeaseOwner::Ha, 20));
        lease.release(LeaseOwner::Manual, LeaseOwner::Auto);
        assert_eq!(lease.active(), LeaseOwner::Auto);
        assert!(lease.auto_allowed());
    }

    #[test]
    fn wizard_timeout_restores_previous_owner() {
        let mut lease = OwnerLease::default();
        lease.acquire(LeaseOwner::Manual, 0);
        lease.acquire(LeaseOwner::Wizard, 100);
        assert!(!lease.expire_wizard(100 + WIZARD_TIMEOUT_MS - 1));
        assert!(lease.expire_wizard(100 + WIZARD_TIMEOUT_MS));
        assert_eq!(lease.active(), LeaseOwner::Manual);
    }
}
