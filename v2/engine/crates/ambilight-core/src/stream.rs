//! Unified V2 LED stream: CRC16, COBS, fragmentation, concealment.

pub const MAGIC: [u8; 2] = *b"AL";
pub const VERSION: u8 = 2;
pub const HEADER_LEN: usize = 12;
pub const CRC_LEN: usize = 2;
pub const MAX_UDP_PAYLOAD: usize = 1200;
pub const KEYFRAME_MS: u64 = 400;
pub const FLAG_STATIC_HOLD: u8 = 0x01;
pub const FLAG_CALIBRATION: u8 = 0x02;
pub const FLAG_CALIB_SINGLE: u8 = FLAG_CALIBRATION;
pub const FLAG_FAST: u8 = 0x04;
pub const FLAG_SOFT: u8 = 0x08;
pub const FLAG_RAW_LOW_LATENCY: u8 = 0x10;
pub const FLAG_FULL: u8 = 0x20;
pub const FLAG_DELTA_RLE: u8 = 0x40;
pub const FLAG_HALF_RES: u8 = 0x80;

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            if crc & 0x8000 != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

pub fn max_leds_per_datagram() -> u16 {
    ((MAX_UDP_PAYLOAD - HEADER_LEN - CRC_LEN) / 3) as u16
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamFrame {
    pub flags: u8,
    pub seq: u16,
    pub led_count: u16,
    pub offset: u16,
    pub rgb: Vec<u8>,
}

impl StreamFrame {
    pub fn chunk_leds(&self) -> u16 {
        if self.flags & (FLAG_DELTA_RLE | FLAG_HALF_RES) != 0 {
            self.led_count.saturating_sub(self.offset)
        } else {
            (self.rgb.len() / 3) as u16
        }
    }
}

pub fn encode_frame(frame: &StreamFrame) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + frame.rgb.len() + CRC_LEN);
    out.extend_from_slice(&MAGIC);
    out.push(VERSION);
    out.push(frame.flags);
    out.extend_from_slice(&frame.seq.to_be_bytes());
    out.extend_from_slice(&frame.led_count.to_be_bytes());
    out.extend_from_slice(&frame.offset.to_be_bytes());
    out.extend_from_slice(&frame.chunk_leds().to_be_bytes());
    out.extend_from_slice(&frame.rgb);
    let crc = crc16(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    TooShort,
    BadMagic,
    BadVersion,
    BadLength,
    BadCrc,
}

pub fn decode_frame(buf: &[u8]) -> Result<StreamFrame, DecodeError> {
    if buf.len() < HEADER_LEN + CRC_LEN {
        return Err(DecodeError::TooShort);
    }
    if buf[0] != MAGIC[0] || buf[1] != MAGIC[1] {
        return Err(DecodeError::BadMagic);
    }
    if buf[2] != VERSION {
        return Err(DecodeError::BadVersion);
    }
    let flags = buf[3];
    let seq = u16::from_be_bytes([buf[4], buf[5]]);
    let led_count = u16::from_be_bytes([buf[6], buf[7]]);
    let offset = u16::from_be_bytes([buf[8], buf[9]]);
    let chunk = u16::from_be_bytes([buf[10], buf[11]]);
    let compressed = flags & (FLAG_DELTA_RLE | FLAG_HALF_RES) != 0;
    let payload_len = buf.len() - HEADER_LEN - CRC_LEN;
    if !compressed {
        let need = HEADER_LEN + chunk as usize * 3 + CRC_LEN;
        if buf.len() != need {
            return Err(DecodeError::BadLength);
        }
    } else if payload_len == 0 && led_count > 0 {
        return Err(DecodeError::BadLength);
    }
    let got = u16::from_be_bytes([buf[buf.len() - 2], buf[buf.len() - 1]]);
    if crc16(&buf[..buf.len() - 2]) != got {
        return Err(DecodeError::BadCrc);
    }
    if offset as u32 + chunk as u32 > led_count as u32 {
        return Err(DecodeError::BadLength);
    }
    Ok(StreamFrame {
        flags,
        seq,
        led_count,
        offset,
        rgb: buf[HEADER_LEN..buf.len() - CRC_LEN].to_vec(),
    })
}

pub fn fragment_rgb(seq: u16, flags: u8, rgb: &[[u8; 3]]) -> Vec<Vec<u8>> {
    let total = rgb.len() as u16;
    let max = max_leds_per_datagram().max(1);
    let mut out = Vec::new();
    let mut offset = 0u16;
    while offset < total {
        let n = (total - offset).min(max);
        let mut payload = Vec::with_capacity(n as usize * 3);
        for px in &rgb[offset as usize..(offset + n) as usize] {
            payload.extend_from_slice(px);
        }
        out.push(encode_frame(&StreamFrame {
            flags,
            seq,
            led_count: total,
            offset,
            rgb: payload,
        }));
        offset += n;
    }
    if out.is_empty() {
        out.push(encode_frame(&StreamFrame {
            flags,
            seq,
            led_count: 0,
            offset: 0,
            rgb: Vec::new(),
        }));
    }
    out
}

pub fn cobs_encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + input.len() / 254 + 2);
    let mut code_idx = 0usize;
    out.push(0);
    let mut code = 1u8;
    for &b in input {
        if b == 0 {
            out[code_idx] = code;
            code_idx = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(b);
            code = code.saturating_add(1);
            if code == 0xFF {
                out[code_idx] = code;
                code_idx = out.len();
                out.push(0);
                code = 1;
            }
        }
    }
    out[code_idx] = code;
    out.push(0);
    out
}

pub fn cobs_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut data = input;
    if data.last() == Some(&0) {
        data = &data[..data.len() - 1];
    }
    if data.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0usize;
    while i < data.len() {
        let code = data[i];
        if code == 0 {
            return None;
        }
        i += 1;
        let copy = (code as usize).saturating_sub(1);
        if i + copy > data.len() {
            return None;
        }
        out.extend_from_slice(&data[i..i + copy]);
        i += copy;
        if code != 0xFF && i < data.len() {
            out.push(0);
        }
    }
    Some(out)
}

/// Split a COBS byte stream on 0x00 and keep the newest valid frame.
pub fn cobs_resync_latest(stream: &[u8]) -> Option<StreamFrame> {
    let mut latest = None;
    for part in stream.split(|b| *b == 0) {
        if part.is_empty() {
            continue;
        }
        if let Some(decoded) = cobs_decode(part) {
            if let Ok(frame) = decode_frame(&decoded) {
                latest = Some(frame);
            }
        }
    }
    latest
}

#[derive(Clone, Debug, Default)]
pub struct FragmentAssembler {
    seq: u16,
    led_count: u16,
    flags: u8,
    buf: Vec<u8>,
    got: Vec<bool>,
    have: bool,
}

impl FragmentAssembler {
    pub fn push(&mut self, frame: StreamFrame) -> Option<(u8, u16, Vec<u8>)> {
        if frame.led_count == 0 || frame.rgb.len() != frame.chunk_leds() as usize * 3 {
            return None;
        }
        if !self.have || self.seq != frame.seq || self.led_count != frame.led_count {
            self.seq = frame.seq;
            self.led_count = frame.led_count;
            self.flags = frame.flags;
            self.buf = vec![0u8; frame.led_count as usize * 3];
            self.got = vec![false; frame.led_count as usize];
            self.have = true;
        }
        let start = frame.offset as usize;
        let n = frame.chunk_leds() as usize;
        if start + n > self.got.len() {
            return None;
        }
        self.buf[start * 3..(start + n) * 3].copy_from_slice(&frame.rgb);
        for slot in &mut self.got[start..start + n] {
            *slot = true;
        }
        if self.got.iter().all(|g| *g) {
            self.have = false;
            Some((self.flags, self.led_count, self.buf.clone()))
        } else {
            None
        }
    }
}

pub fn seq_is_newer(seq: u16, last: u16, have: bool) -> bool {
    if !have {
        return true;
    }
    seq != last && seq.wrapping_sub(last) < 0x8000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConcealPhase {
    Track,
    Hold,
    Fade,
}

pub fn conceal_phase(age_ms: u32, static_hold: bool) -> ConcealPhase {
    if static_hold {
        return ConcealPhase::Hold;
    }
    if age_ms <= 150 {
        ConcealPhase::Track
    } else if age_ms <= 5000 {
        ConcealPhase::Hold
    } else {
        ConcealPhase::Fade
    }
}

pub fn ema_alpha(dt_s: f32, tau_s: f32) -> f32 {
    if tau_s <= 0.0 {
        return 1.0;
    }
    1.0 - (-dt_s / tau_s).exp()
}

pub fn tau_for_flags(flags: u8) -> f32 {
    if flags & FLAG_FAST != 0 {
        0.028
    } else if flags & FLAG_SOFT != 0 {
        0.075
    } else {
        0.045
    }
}

pub fn uses_v21_protocol(fw: &str) -> bool {
    let mut parts = fw.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 2 || (major == 2 && minor >= 1)
}

pub fn uses_v22_protocol(fw: &str) -> bool {
    let mut parts = fw.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 2 || (major == 2 && minor >= 2)
}

pub fn rle_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < data.len() {
        let v = data[i];
        let mut n = 1u8;
        while i + (n as usize) < data.len() && data[i + n as usize] == v && n < 255 {
            n += 1;
        }
        out.push(n);
        out.push(v);
        i += n as usize;
    }
    out
}

pub fn rle_decode(data: &[u8], expect: usize) -> Option<Vec<u8>> {
    if data.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(expect);
    let mut i = 0usize;
    while i + 1 < data.len() {
        let n = data[i] as usize;
        let v = data[i + 1];
        if n == 0 {
            return None;
        }
        out.extend(std::iter::repeat(v).take(n));
        i += 2;
    }
    if out.len() != expect {
        return None;
    }
    Some(out)
}

pub fn delta_bytes(prev: &[u8], curr: &[u8]) -> Vec<u8> {
    curr.iter()
        .enumerate()
        .map(|(i, c)| c.wrapping_sub(*prev.get(i).unwrap_or(&0)))
        .collect()
}

pub fn apply_delta(prev: &[u8], delta: &[u8]) -> Vec<u8> {
    delta
        .iter()
        .enumerate()
        .map(|(i, d)| prev.get(i).copied().unwrap_or(0).wrapping_add(*d))
        .collect()
}

pub fn half_res_rgb(rgb: &[[u8; 3]]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < rgb.len() {
        out.extend_from_slice(&rgb[i]);
        i += 2;
    }
    out
}

pub fn half_res_expand(payload: &[u8], led_count: u16) -> Option<Vec<u8>> {
    if payload.len() % 3 != 0 {
        return None;
    }
    let samples = payload.len() / 3;
    let mut out = vec![0u8; led_count as usize * 3];
    for led in 0..led_count as usize {
        let a = (led / 2).min(samples.saturating_sub(1));
        let b = ((led + 1) / 2).min(samples.saturating_sub(1));
        for c in 0..3 {
            let va = payload[a * 3 + c] as u16;
            let vb = payload[b * 3 + c] as u16;
            out[led * 3 + c] = if led % 2 == 0 {
                va as u8
            } else {
                ((va + vb) / 2) as u8
            };
        }
    }
    Some(out)
}

pub fn raw_rgb_bytes(rgb: &[[u8; 3]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgb.len() * 3);
    for px in rgb {
        out.extend_from_slice(px);
    }
    out
}

pub fn expand_frame_rgb(frame: &StreamFrame, prev: &[u8]) -> Option<Vec<u8>> {
    let expect = frame.led_count as usize * 3;
    if frame.flags & FLAG_DELTA_RLE != 0 {
        let delta = rle_decode(&frame.rgb, expect)?;
        return Some(apply_delta(prev, &delta));
    }
    if frame.flags & FLAG_HALF_RES != 0 {
        return half_res_expand(&frame.rgb, frame.led_count);
    }
    if frame.rgb.len() == expect {
        Some(frame.rgb.clone())
    } else {
        None
    }
}

/// Choose FULL / DELTA_RLE / HALF_RES. Gaming and calibration stay 1:1 FULL.
pub fn encode_transport(
    seq: u16,
    flags: u8,
    rgb: &[[u8; 3]],
    prev: &[u8],
    keyframe: bool,
    allow_half_res: bool,
) -> Vec<u8> {
    encode_transport_mode(seq, flags, rgb, prev, keyframe, allow_half_res, false)
}

/// `force_full` is Compatibility mode: every frame is uncompressed FULL RGB.
pub fn encode_transport_mode(
    seq: u16,
    mut flags: u8,
    rgb: &[[u8; 3]],
    prev: &[u8],
    keyframe: bool,
    allow_half_res: bool,
    force_full: bool,
) -> Vec<u8> {
    let raw = raw_rgb_bytes(rgb);
    let gaming = flags & FLAG_RAW_LOW_LATENCY != 0;
    let calib = flags & FLAG_CALIB_SINGLE != 0;
    flags &= !(FLAG_FULL | FLAG_DELTA_RLE | FLAG_HALF_RES);
    if force_full || gaming || calib || keyframe || prev.len() != raw.len() {
        flags |= FLAG_FULL;
        return encode_frame(&StreamFrame {
            flags,
            seq,
            led_count: rgb.len() as u16,
            offset: 0,
            rgb: raw,
        });
    }
    let delta = rle_encode(&delta_bytes(prev, &raw));
    let mut half = Vec::new();
    if allow_half_res {
        half = half_res_rgb(rgb);
    }
    let use_half = allow_half_res && !half.is_empty() && half.len() + 8 < delta.len() && half.len() < raw.len();
    let (payload, extra) = if use_half {
        (half, FLAG_HALF_RES)
    } else if delta.len() < raw.len() {
        (delta, FLAG_DELTA_RLE)
    } else {
        (raw, FLAG_FULL)
    };
    flags |= extra;
    encode_frame(&StreamFrame {
        flags,
        seq,
        led_count: rgb.len() as u16,
        offset: 0,
        rgb: payload,
    })
}
