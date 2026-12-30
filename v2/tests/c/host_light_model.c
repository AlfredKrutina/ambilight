#include "host_light_model.h"

#include <string.h>

#include "al_config.h"
#include "stream_proto.h"

static uint16_t s_count = 0;
static uint8_t s_rgb[AL_LED_MAX * 3];
static uint16_t s_seq;
static int s_have_seq;
static int s_streaming;
static int s_calib;
static int s_override;
static al_light_stats_t s_stats;
static const char *s_drop_reason = "none";

void host_light_reset(void) {
  s_count = 0;
  memset(s_rgb, 0, sizeof(s_rgb));
  s_seq = 0;
  s_have_seq = 0;
  s_streaming = 0;
  s_calib = 0;
  s_override = 0;
  memset(&s_stats, 0, sizeof(s_stats));
  s_drop_reason = "none";
}

const uint8_t *host_light_rgb(void) { return s_rgb; }

uint16_t host_light_count(void) { return s_count; }

bool al_light_seq_accept(uint32_t seq) {
  if (seq == 0) {
    return true;
  }
  if (s_have_seq && !al_seq_newer((uint16_t)seq, s_seq, true) && (uint16_t)seq != s_seq) {
    s_stats.dropped_seq++;
    s_drop_reason = "old_seq";
    return false;
  }
  s_seq = (uint16_t)seq;
  s_have_seq = 1;
  return true;
}

void al_light_note_crc_err(void) { s_stats.crc_err++; }

void al_light_note_drop(const char *reason) {
  if (reason && reason[0]) {
    s_drop_reason = reason;
  }
}

void al_light_submit_stream(const uint8_t *rgb, uint16_t count, uint16_t offset, uint16_t seq,
                            uint8_t flags) {
  if (!rgb || count == 0) {
    al_light_note_drop("bad_led_count");
    return;
  }
  const int calib_frame = (flags & AL_FLAG_CALIB_SINGLE) != 0;
  if (s_calib && !calib_frame) {
    s_drop_reason = "owner_blocked";
    return;
  }
  if (!al_light_seq_accept(seq)) {
    return;
  }
  if (calib_frame) {
    s_calib = 1;
    s_override = 1;
  } else {
    s_calib = 0;
    s_override = 0;
  }
  if (offset == 0 && count >= 1 && count <= AL_LED_MAX) {
    s_count = count;
  }
  if (offset >= s_count) {
    return;
  }
  uint16_t n = count;
  if ((uint32_t)offset + n > s_count) {
    n = (uint16_t)(s_count - offset);
  }
  memcpy(s_rgb + offset * 3, rgb, (size_t)n * 3);
  if (offset == 0 && n < s_count) {
    memset(s_rgb + n * 3, 0, (size_t)(s_count - n) * 3);
  }
  s_streaming = 1;
  s_stats.accepted_frames++;
  s_drop_reason = "none";
}

void al_light_stats(al_light_stats_t *out) {
  if (!out) {
    return;
  }
  *out = s_stats;
  out->last_drop_reason = s_drop_reason ? s_drop_reason : "none";
  if (s_calib) {
    out->active_owner = "wizard";
  } else if (s_streaming) {
    out->active_owner = "stream";
  } else if (s_override) {
    out->active_owner = "manual";
  } else {
    out->active_owner = "home";
  }
  out->last_led0_r = s_rgb[0];
  out->last_led0_g = s_rgb[1];
  out->last_led0_b = s_rgb[2];
}
