pub mod calibration;
pub mod detector;
pub mod device;
pub mod governor;
pub mod ha;
pub mod legacy;
pub mod mapping;
pub mod music;
pub mod overlay_geom;
pub mod owner;
pub mod profile;
pub mod scan;
pub mod protocol;
pub mod seq;
pub mod stream;

pub use calibration::{
    bypass_brightness_gamma, calib_stream_flags, corner_frame, count_step_frame, pad_strip,
    single_led_frame, strip_len_for_preview, uses_calib_single, CORNER_COLOR,
};
pub use detector::{ActivityDetector, ActivityMode, DetectorInput, ScreenProfile};
pub use device::{DeviceKey, DeviceRecord, DeviceRegistry, TransportKind};
pub use governor::{Governor, GovernorMode, GovernorSample};
pub use ha::{HaHandoff, HomeState};
pub use legacy::{legacy_ota_fits, LegacyOtaPlan, LEGACY_OTA_SLOT_BYTES};
pub use mapping::{
    aspect_label, default_corner_leds, monitor_aspect, AnchorPoint, CanvasPos, CornerAnchor,
    MonitorInfo, Rotation, SamplingLut, StripDevice, StripLayout, StripSegment,
    align_strip_to_led_count, build_sampling_lut_ex, default_strip_for_monitor, ensure_default_layouts,
    rescale_layout_count, strip_geometry_empty,
};
pub use music::{map_music_leds, MusicFeatures, MusicProfile};
pub use overlay_geom::{
    highlight_side, overlay_draws_corner_crosses, overlay_draws_grid, overlay_edges, OverlayEdges,
    OverlayMonitorGeom, SideEdges,
};
pub use owner::{LeaseOwner, OwnerLease, WIZARD_TIMEOUT_MS};
pub use profile::{apply_profile_rgb, LetterboxState};
pub use scan::{
    band_rect, clamp_margins, effective_margins, fill_layout_rects, pct_to_px, Edge, LedSampleRect,
    LetterboxPct, ScanMargins, SideMargin,
};
pub use protocol::{
    ids_same_board, is_legacy_firmware, led_count_is_set, legacy_id_from_v2, parse_beacon,
    parse_legacy_pong, prefer_canonical_id, sanitize_led_count, DeviceId, LED_COUNT_MAX,
    LED_COUNT_MIN,
};
pub use seq::SeqGate;
pub use stream::{
    cobs_decode, cobs_encode, conceal_phase, crc16, decode_frame, encode_frame, encode_transport,
    expand_frame_rgb, fragment_rgb, half_res_expand, seq_is_newer, uses_v22_protocol, ConcealPhase,
    FragmentAssembler, StreamFrame, FLAG_CALIBRATION, FLAG_CALIB_SINGLE, FLAG_DELTA_RLE, FLAG_FAST,
    FLAG_FULL, FLAG_HALF_RES, FLAG_RAW_LOW_LATENCY, FLAG_SOFT, FLAG_STATIC_HOLD, KEYFRAME_MS,
    MAX_UDP_PAYLOAD, encode_transport_mode,
};
