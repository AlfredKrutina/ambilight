/// Drop packets whose sequence is older than the last accepted one.
/// `seq == 0` means "no sequencing" and is always accepted.
#[derive(Clone, Debug, Default)]
pub struct SeqGate {
    last: u32,
    have: bool,
}

impl SeqGate {
    pub fn accept(&mut self, seq: u32) -> bool {
        if seq == 0 {
            return true;
        }
        if self.have && seq < self.last {
            return false;
        }
        self.last = seq;
        self.have = true;
        true
    }

    pub fn last(&self) -> Option<u32> {
        if self.have {
            Some(self.last)
        } else {
            None
        }
    }
}
