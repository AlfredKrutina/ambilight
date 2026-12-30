#include "stream_rx.h"

#include <string.h>

#include "al_config.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "light_model.h"
#include "stream_proto.h"

static SemaphoreHandle_t s_mu;
static al_frag_t s_frag;
static uint8_t s_prev_rgb[AL_LED_MAX * 3];
static uint8_t s_full_rgb[AL_LED_MAX * 3];
static uint16_t s_prev_count;
static bool s_have_baseline;

static void note_decode(al_dec_err_t err) {
  if (err == AL_DEC_BAD_CRC) {
    al_light_note_drop("bad_crc");
    al_light_note_crc_err();
  } else if (err == AL_DEC_BAD_LED_COUNT) {
    al_light_note_drop("bad_led_count");
  } else {
    al_light_note_drop("bad_len");
  }
}

static void store_baseline(uint16_t count, const uint8_t *rgb) {
  memcpy(s_prev_rgb, rgb, (size_t)count * 3);
  s_prev_count = count;
  s_have_baseline = true;
}

static void apply_complete(uint8_t flags, uint16_t seq, uint16_t count, const uint8_t *rgb) {
  store_baseline(count, rgb);
  al_light_submit_stream(rgb, count, 0, seq, flags);
}

void al_stream_rx_init(void) {
  if (s_mu) {
    return;
  }
  s_mu = xSemaphoreCreateMutex();
  al_frag_reset(&s_frag);
  s_have_baseline = false;
  s_prev_count = 0;
}

void al_stream_rx_invalidate_baseline(void) {
  if (s_mu) {
    xSemaphoreTake(s_mu, portMAX_DELAY);
  }
  s_have_baseline = false;
  s_prev_count = 0;
  al_frag_reset(&s_frag);
  if (s_mu) {
    xSemaphoreGive(s_mu);
  }
}

void al_stream_rx_bytes(const uint8_t *buf, size_t len, al_rx_src_t src) {
  if (!buf || len == 0) {
    al_light_note_drop("bad_len");
    return;
  }
  if (src == AL_RX_UDP && len > AL_PROTO_MAX_UDP) {
    al_light_note_drop("bad_len");
    return;
  }
  if (!s_mu) {
    al_stream_rx_init();
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);

  al_frame_t fr;
  al_dec_err_t err = al_proto_decode_ex(buf, len, &fr);
  if (err != AL_DEC_OK) {
    note_decode(err);
    xSemaphoreGive(s_mu);
    return;
  }

  const bool compressed = (fr.flags & (AL_FLAG_DELTA_RLE | AL_FLAG_HALF_RES)) != 0;
  const bool complete = !compressed && fr.offset == 0 && fr.chunk == fr.led_count;

  if (fr.flags & AL_FLAG_DELTA_RLE) {
    if (!s_have_baseline || s_prev_count != fr.led_count) {
      al_light_note_drop("delta_no_baseline");
      xSemaphoreGive(s_mu);
      return;
    }
    if (!al_expand_rgb(&fr, s_prev_rgb, s_full_rgb, AL_LED_MAX)) {
      al_light_note_drop("bad_len");
      xSemaphoreGive(s_mu);
      return;
    }
    apply_complete(fr.flags, fr.seq, fr.led_count, s_full_rgb);
    xSemaphoreGive(s_mu);
    return;
  }

  if (fr.flags & AL_FLAG_HALF_RES) {
    if (!al_expand_rgb(&fr, s_prev_rgb, s_full_rgb, AL_LED_MAX)) {
      al_light_note_drop("bad_len");
      xSemaphoreGive(s_mu);
      return;
    }
    apply_complete(fr.flags, fr.seq, fr.led_count, s_full_rgb);
    xSemaphoreGive(s_mu);
    return;
  }

  if (complete) {
    if (!al_expand_rgb(&fr, s_prev_rgb, s_full_rgb, AL_LED_MAX)) {
      al_light_note_drop("bad_len");
      xSemaphoreGive(s_mu);
      return;
    }
    /* FULL always overwrites strip state and restores the delta baseline. */
    apply_complete(fr.flags, fr.seq, fr.led_count, s_full_rgb);
    xSemaphoreGive(s_mu);
    return;
  }

  if (compressed) {
    al_light_note_drop("bad_len");
    xSemaphoreGive(s_mu);
    return;
  }

  if (al_frag_push(&s_frag, &fr)) {
    apply_complete(s_frag.flags | AL_FLAG_FULL, s_frag.seq, s_frag.led_count, s_frag.buf);
  }
  xSemaphoreGive(s_mu);
}
