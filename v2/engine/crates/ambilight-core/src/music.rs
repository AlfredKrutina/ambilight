//! Music-mode LED mapper. `energy` is independent of lamp brightness.

/// Live audio features from WASAPI loopback (or a stub). All fields 0..1 except silent.
#[derive(Clone, Copy, Debug, Default)]
pub struct MusicFeatures {
    pub energy: f32,
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub beat: f32,
    pub silent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicProfile {
    Pulse,
    Spectrum,
    Bass,
    Ambient,
}

impl MusicProfile {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "pulse" => Self::Pulse,
            "bass" => Self::Bass,
            "ambient" => Self::Ambient,
            _ => Self::Spectrum,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pulse => "pulse",
            Self::Spectrum => "spectrum",
            Self::Bass => "bass",
            Self::Ambient => "ambient",
        }
    }
}

impl Default for MusicProfile {
    fn default() -> Self {
        Self::Spectrum
    }
}

const AMBIENT: [u8; 3] = [10, 8, 16];
const MAX_VAL: f32 = 0.78;

fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn hsv(h: f32, s: f32, v: f32) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

fn sensitivity(energy_pct: u8) -> f32 {
    let g = (energy_pct.min(100) as f32) / 100.0;
    0.28 + g * 1.22
}

fn drive(v: f32, sens: f32) -> f32 {
    let x = clamp01(v) * sens;
    (x / (1.0 + x * 0.72)).clamp(0.0, 1.0)
}

fn led_t(i: usize, n: usize) -> f32 {
    if n <= 1 {
        0.0
    } else {
        i as f32 / (n - 1) as f32
    }
}

fn spectrum_weights(t: f32) -> (f32, f32, f32) {
    let bass = (1.0 - t * 1.55).clamp(0.0, 1.0);
    let treble = ((t - 0.38) / 0.62).clamp(0.0, 1.0);
    let mid = (1.0 - (t - 0.48).abs() * 2.15).clamp(0.0, 1.0);
    (bass, mid, treble)
}

fn mix_band(t: f32, bass: f32, mid: f32, treble: f32) -> f32 {
    let (wb, wm, wt) = spectrum_weights(t);
    (bass * wb + mid * wm + treble * wt).clamp(0.0, 1.0)
}

fn spectrum_hue(t: f32, bass: f32, treble: f32) -> f32 {
    let (wb, wm, wt) = spectrum_weights(t);
    let w = (wb + wm + wt).max(0.001);
    ((0.02 * wb + 0.42 * wm + 0.74 * wt) / w + bass * 0.02 - treble * 0.03).rem_euclid(1.0)
}

fn lit(hue: f32, sat: f32, val: f32) -> [u8; 3] {
    hsv(hue, sat.clamp(0.55, 0.96), val.clamp(0.0, MAX_VAL))
}

/// Map live audio to LED RGB. `energy_pct` is the Music energy control (0..100),
/// not lamp brightness. Silence holds a dim ambient, never a frozen Screen sample.
pub fn map_music_leds(
    led_count: u16,
    features: MusicFeatures,
    energy_pct: u8,
    profile: MusicProfile,
) -> Vec<[u8; 3]> {
    let n = led_count.max(1) as usize;
    let gain = (energy_pct.min(100) as f32) / 100.0;
    if features.silent || clamp01(features.energy) * gain.max(0.08) < 0.018 {
        return vec![AMBIENT; n];
    }
    let sens = sensitivity(energy_pct);
    let energy = drive(features.energy, sens);
    let bass = drive(features.bass, sens);
    let mid = drive(features.mid, sens);
    let treble = drive(features.treble, sens);
    let beat = drive(features.beat, sens);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = led_t(i, n);
        let px = match profile {
            MusicProfile::Spectrum => {
                let level = mix_band(t, bass, mid, treble);
                let hue = spectrum_hue(t, bass, treble);
                let val = 0.07 + level * 0.62 + beat * 0.08 * (1.0 - t);
                lit(hue, 0.78 + mid * 0.14, val)
            }
            MusicProfile::Pulse => {
                let hue = (0.78 - bass * 0.42 + treble * 0.16).rem_euclid(1.0);
                let wave = 0.82 + 0.18 * ((t * 6.2832 + beat * 2.2).sin() * 0.5 + 0.5);
                let val = (0.08 + energy * 0.48 + beat * 0.22) * wave;
                lit(hue, 0.72 + mid * 0.18, val)
            }
            MusicProfile::Bass => {
                let hue = (0.03 + mid * 0.06 + t * 0.04).rem_euclid(1.0);
                let spark = treble * 0.16 * (((i as f32) * 12.9898).sin().abs());
                let val = 0.06 + bass * 0.58 + beat * 0.18 + spark;
                lit(hue, 0.86, val)
            }
            MusicProfile::Ambient => {
                let hue = (0.58 + mid * 0.12 + t * 0.10 + bass * 0.04).rem_euclid(1.0);
                let level = mix_band(t, bass * 0.55, mid * 0.7, treble * 0.4);
                let val = 0.06 + energy * 0.28 + level * 0.22;
                lit(hue, 0.62 + mid * 0.12, val)
            }
        };
        out.push(px);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud() -> MusicFeatures {
        MusicFeatures {
            energy: 0.8,
            bass: 0.7,
            mid: 0.45,
            treble: 0.35,
            beat: 0.6,
            silent: false,
        }
    }

    fn sum(v: &[[u8; 3]]) -> u32 {
        v.iter().map(|p| p[0] as u32 + p[1] as u32 + p[2] as u32).sum()
    }

    fn max_ch(v: &[[u8; 3]]) -> u8 {
        v.iter().flat_map(|p| p.iter().copied()).max().unwrap_or(0)
    }

    #[test]
    fn energy_is_not_brightness() {
        let feat = loud();
        let low = map_music_leds(16, feat, 20, MusicProfile::Spectrum);
        let high = map_music_leds(16, feat, 90, MusicProfile::Spectrum);
        assert!(sum(&high) > sum(&low), "music energy must scale the mapper");
        let bri_scaled: Vec<[u8; 3]> = high
            .iter()
            .map(|p| {
                [
                    ((p[0] as u16 * 20) / 100) as u8,
                    ((p[1] as u16 * 20) / 100) as u8,
                    ((p[2] as u16 * 20) / 100) as u8,
                ]
            })
            .collect();
        assert_ne!(low, bri_scaled, "energy is not a copy of brightness");
    }

    #[test]
    fn silence_holds_dim_ambient() {
        let feat = MusicFeatures {
            energy: 0.0,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            beat: 0.0,
            silent: true,
        };
        for profile in [
            MusicProfile::Pulse,
            MusicProfile::Spectrum,
            MusicProfile::Bass,
            MusicProfile::Ambient,
        ] {
            let out = map_music_leds(8, feat, 80, profile);
            assert!(out.iter().all(|p| *p == AMBIENT));
            assert_ne!(out[0], [8, 6, 4]);
        }
    }

    #[test]
    fn spectrum_spreads_bands_across_strip() {
        let bass_feat = MusicFeatures {
            energy: 0.7,
            bass: 0.95,
            mid: 0.08,
            treble: 0.04,
            beat: 0.2,
            silent: false,
        };
        let treble_feat = MusicFeatures {
            energy: 0.7,
            bass: 0.04,
            mid: 0.08,
            treble: 0.95,
            beat: 0.1,
            silent: false,
        };
        let bass_out = map_music_leds(30, bass_feat, 80, MusicProfile::Spectrum);
        let treble_out = map_music_leds(30, treble_feat, 80, MusicProfile::Spectrum);
        let head = |v: &[[u8; 3]]| sum(&v[..8]);
        let tail = |v: &[[u8; 3]]| sum(&v[22..]);
        assert!(head(&bass_out) > tail(&bass_out), "bass should light the start of the strip");
        assert!(tail(&treble_out) > head(&treble_out), "treble should light the end of the strip");
        assert_ne!(bass_out[0], bass_out[29]);
    }

    #[test]
    fn profiles_change_mapping() {
        let feat = loud();
        let pulse = map_music_leds(24, feat, 75, MusicProfile::Pulse);
        let spectrum = map_music_leds(24, feat, 75, MusicProfile::Spectrum);
        let bass = map_music_leds(24, feat, 75, MusicProfile::Bass);
        let ambient = map_music_leds(24, feat, 75, MusicProfile::Ambient);
        assert_ne!(pulse, spectrum);
        assert_ne!(spectrum, bass);
        assert_ne!(bass, ambient);
        assert!(sum(&ambient) < sum(&pulse), "ambient stays calmer than pulse");
    }

    #[test]
    fn high_energy_does_not_blow_white() {
        let feat = MusicFeatures {
            energy: 1.0,
            bass: 1.0,
            mid: 1.0,
            treble: 1.0,
            beat: 1.0,
            silent: false,
        };
        let out = map_music_leds(20, feat, 100, MusicProfile::Pulse);
        assert!(max_ch(&out) < 250, "energy must not clip the strip to white");
        assert!(out.iter().any(|p| p[0] != p[1] || p[1] != p[2]), "output stays chromatic");
    }
}
