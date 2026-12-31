#include "light_model.h"

#include <math.h>
#include <string.h>

#include "al_config.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "led_strip.h"
#include "led_strip_spi.h"
#include "nvs_store.h"
#include "stream_proto.h"
#include "stream_rx.h"

static const char *TAG = "al_light";

static led_strip_handle_t s_strip;
static SemaphoreHandle_t s_mu;
static uint16_t s_count = AL_LED_DEFAULT;
static bool s_count_set;
static uint8_t s_prev[AL_LED_MAX * 3];
static uint8_t s_target[AL_LED_MAX * 3];
static uint8_t s_display[AL_LED_MAX * 3];
static bool s_power = true;
static uint8_t s_bri = 40;
static uint8_t s_cr = 255, s_cg = 180, s_cb = 50;
static al_mode_t s_mode = AL_MODE_HOME;
static uint16_t s_seq;
static bool s_have_seq;
static int64_t s_last_stream_us;
static int64_t s_last_render_us;
static bool s_streaming;
static bool s_override;
static bool s_static_hold;
static bool s_returning;
static uint8_t s_flags;
static uint16_t s_cal_n;
static bool s_calib;
static int64_t s_calib_until_us;
static int64_t s_identify_until;
static al_home_state_t s_home;
static const char *s_backend = "spi-dma";
static uint32_t s_rx_count;
static int64_t s_rx_window_us;
static al_light_stats_t s_stats;
static const char *s_drop_reason = "none";
static bool s_wizard_from_stream;

static float cosine_gamma(float t01) {
  if (t01 < 0.f) {
    t01 = 0.f;
  }
  if (t01 > 1.f) {
    t01 = 1.f;
  }
  float c = 0.5f * (1.f - cosf(t01 * 3.14159265f));
  return powf(c, 2.2f);
}

static uint32_t render_period_ms(uint16_t n) {
  if (n <= 300) {
    return 16;
  }
  uint32_t tx_us = (uint32_t)n * 30u + 400u;
  uint32_t hz = 1000000u / tx_us;
  if (hz > 60) {
    hz = 60;
  }
  if (hz < 16) {
    hz = 16;
  }
  return 1000u / hz;
}

static void fill_solid(uint8_t *dst, uint16_t n, uint8_t r, uint8_t g, uint8_t b,
                       uint8_t bri) {
  for (uint16_t i = 0; i < n; i++) {
    dst[i * 3 + 0] = (uint8_t)((r * bri) / 100);
    dst[i * 3 + 1] = (uint8_t)((g * bri) / 100);
    dst[i * 3 + 2] = (uint8_t)((b * bri) / 100);
  }
  if (n < AL_LED_MAX) {
    memset(dst + n * 3, 0, (size_t)(AL_LED_MAX - n) * 3);
  }
}

/* The only runtime path that may call led_strip_refresh(). */
static void push_display_unlocked(void);

static void snap_off_unlocked(void) {
  s_streaming = false;
  s_static_hold = false;
  s_have_seq = false;
  s_power = false;
  s_mode = AL_MODE_OFF;
  memset(s_target, 0, sizeof(s_target));
  memset(s_display, 0, sizeof(s_display));
  /* Explicit off must reach the strip now, not on the next 16 ms render tick. */
  push_display_unlocked();
}

static void push_display_unlocked(void) {
  if (!s_strip) {
    return;
  }
  uint16_t n = s_count;
  if (s_cal_n > n) {
    n = s_cal_n;
  }
  if (n > AL_LED_MAX) {
    n = AL_LED_MAX;
  }
  const int force_dark =
      (!s_power || s_mode == AL_MODE_OFF) && !s_identify_until && !s_calib && !s_cal_n;
  for (uint16_t i = 0; i < n; i++) {
    if (force_dark) {
      led_strip_set_pixel(s_strip, i, 0, 0, 0);
    } else {
      led_strip_set_pixel(s_strip, i, s_display[i * 3 + 0], s_display[i * 3 + 1],
                          s_display[i * 3 + 2]);
    }
  }
  for (uint16_t i = n; i < AL_LED_MAX; i++) {
    led_strip_set_pixel(s_strip, i, 0, 0, 0);
  }
  led_strip_refresh(s_strip);
}

static void home_target_unlocked(void) {
  if (!s_power || s_mode == AL_MODE_OFF) {
    memset(s_target, 0, sizeof(s_target));
  } else {
    fill_solid(s_target, s_count, s_cr, s_cg, s_cb, s_bri);
  }
}

static float tau_s(void) {
  if (s_flags & AL_FLAG_RAW_LOW_LATENCY) {
    return 0.005f;
  }
  if (s_flags & AL_FLAG_FAST) {
    return 0.028f;
  }
  if (s_flags & AL_FLAG_SOFT) {
    return 0.130f;
  }
  return 0.055f;
}

static void ema_toward(uint8_t *dst, const uint8_t *src, uint16_t n, float alpha) {
  if (alpha > 1.f) {
    alpha = 1.f;
  }
  if (alpha < 0.f) {
    alpha = 0.f;
  }
  for (uint16_t i = 0; i < n * 3; i++) {
    float v = (float)dst[i] + ((float)src[i] - (float)dst[i]) * alpha;
    if (v < 0.f) {
      v = 0.f;
    }
    if (v > 255.f) {
      v = 255.f;
    }
    int iv = (int)(v + 0.5f);
    if (src[i] == 0 && dst[i] > 0) {
      /* uint8 rounding otherwise stalls at 1..3 and leaves a dim leftover. */
      if (iv >= (int)dst[i]) {
        iv = (int)dst[i] - 1;
      }
      if (v < 1.f) {
        iv = 0;
      }
    }
    if (iv < 0) {
      iv = 0;
    }
    dst[i] = (uint8_t)iv;
  }
}

static void render_once(void) {
  int64_t now = esp_timer_get_time();
  float dt = s_last_render_us ? (float)(now - s_last_render_us) / 1000000.f : 0.016f;
  if (dt < 0.001f) {
    dt = 0.001f;
  }
  if (dt > 0.08f) {
    dt = 0.08f;
  }
  s_last_render_us = now;

  xSemaphoreTake(s_mu, portMAX_DELAY);
  memcpy(s_prev, s_display, sizeof(s_prev));

  if (s_identify_until && now < s_identify_until) {
    fill_solid(s_display, s_count, 0, 0, 255, 40);
    push_display_unlocked();
    xSemaphoreGive(s_mu);
    return;
  }
  s_identify_until = 0;

  if (s_calib && s_calib_until_us && now > s_calib_until_us) {
    s_calib = false;
    s_cal_n = 0;
    s_override = false;
    s_wizard_from_stream = false;
    s_calib_until_us = 0;
    /* Leave HOME/STREAM decision to the timeout path; do not freeze. */
  }

  if (s_calib) {
    memcpy(s_display, s_target, sizeof(s_display));
    push_display_unlocked();
    xSemaphoreGive(s_mu);
    return;
  }

  if (s_cal_n) {
    uint16_t n = s_cal_n;
    if (n > AL_LED_MAX) {
      n = AL_LED_MAX;
    }
    memset(s_display, 0, sizeof(s_display));
    if (n >= 1) {
      uint16_t i = (uint16_t)(n - 1);
      s_display[i * 3 + 0] = 255;
      s_display[i * 3 + 1] = 255;
      s_display[i * 3 + 2] = 255;
    }
    push_display_unlocked();
    xSemaphoreGive(s_mu);
    return;
  }

  uint32_t age_ms = 0;
  if (s_streaming && s_last_stream_us) {
    age_ms = (uint32_t)((now - s_last_stream_us) / 1000);
    if (age_ms <= AL_STREAM_HOLD_MS && age_ms > s_stats.max_gap_ms) {
      s_stats.max_gap_ms = age_ms;
    }
  }

  if (!s_streaming && s_power && s_mode == AL_MODE_HOME) {
    home_target_unlocked();
    memcpy(s_display, s_target, (size_t)s_count * 3);
  } else if (!s_streaming) {
    snap_off_unlocked();
  } else if (age_ms > AL_STREAM_TIMEOUT_MS) {
    snap_off_unlocked();
  } else if ((s_static_hold || (s_flags & AL_FLAG_RAW_LOW_LATENCY)) &&
             age_ms <= AL_STREAM_HOLD_MS) {
    memcpy(s_display, s_target, (size_t)s_count * 3);
  } else if (age_ms <= 150) {
    float alpha = 1.f - expf(-dt / tau_s());
    if (s_returning) {
      alpha *= 0.55f;
      if (alpha > 0.35f) {
        s_returning = false;
      }
    }
    ema_toward(s_display, s_target, s_count, alpha);
  } else if (age_ms <= AL_STREAM_HOLD_MS) {
    s_returning = true;
    s_stats.late_frames++;
  } else {
    /* Hold expired: fade toward dark. EMA snap-to-zero avoids a leftover 1..3 glow. */
    memset(s_target, 0, sizeof(s_target));
    ema_toward(s_display, s_target, s_count, 1.f - expf(-dt / 0.45f));
  }

  push_display_unlocked();
  xSemaphoreGive(s_mu);
}

static void render_task(void *arg) {
  (void)arg;
  while (1) {
    render_once();
    vTaskDelay(pdMS_TO_TICKS(render_period_ms(s_count)));
  }
}

void al_light_init(uint16_t led_count) {
  s_mu = xSemaphoreCreateMutex();
  s_count_set = led_count >= 1 && led_count <= AL_LED_MAX;
  if (!s_count_set) {
    led_count = AL_LED_DEFAULT;
  }
  s_count = led_count;
  memset(s_prev, 0, sizeof(s_prev));
  memset(s_target, 0, sizeof(s_target));
  memset(s_display, 0, sizeof(s_display));
  al_nvs_load_home(&s_home);
  s_power = s_home.power;
  s_bri = s_home.bri;
  s_cr = s_home.r;
  s_cg = s_home.g;
  s_cb = s_home.b;

  led_strip_config_t strip_config = {
      .strip_gpio_num = AL_LED_GPIO,
      .max_leds = AL_LED_MAX,
      .led_model = LED_MODEL_WS2812,
      .led_pixel_format = LED_PIXEL_FORMAT_GRB,
      .flags = {.invert_out = false},
  };
  led_strip_spi_config_t spi_config = {
      .spi_bus = SPI2_HOST,
      .flags.with_dma = true,
  };
  ESP_ERROR_CHECK(led_strip_new_spi_device(&strip_config, &spi_config, &s_strip));
  s_backend = "spi-dma";
  s_drop_reason = "none";
  s_stats.last_drop_reason = "none";
  s_stats.active_owner = "home";
  ESP_LOGI(TAG, "LED gpio=%d count=%u WS2812 GRB backend=%s SPI2_HOST DMA",
           AL_LED_GPIO, (unsigned)s_count, s_backend);
}

void al_light_start_render(void) {
  xTaskCreate(render_task, "al_render", 4096, NULL, 8, NULL);
}

void al_light_set_led_count(uint16_t n) {
  if (n < 1 || n > AL_LED_MAX) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_count = n;
  s_count_set = true;
  xSemaphoreGive(s_mu);
  al_nvs_set_led_count(n);
}

uint16_t al_light_led_count(void) { return s_count_set ? s_count : 0; }

void al_light_boot_clear(void) {
  xSemaphoreTake(s_mu, portMAX_DELAY);
  memset(s_display, 0, sizeof(s_display));
  if (s_strip) {
    led_strip_clear(s_strip);
    led_strip_refresh(s_strip);
  }
  xSemaphoreGive(s_mu);
}

void al_light_boot_fade(uint32_t duration_ms, bool safe_mode) {
  uint8_t cap = safe_mode ? 12 : 28;
  uint8_t bri = s_bri < cap ? s_bri : cap;
  const int steps = 40;
  int step_ms = (int)duration_ms / steps;
  if (step_ms < 10) {
    step_ms = 10;
  }
  for (int i = 0; i <= steps; i++) {
    float e = cosine_gamma((float)i / (float)steps);
    uint8_t b = (uint8_t)(bri * e);
    xSemaphoreTake(s_mu, portMAX_DELAY);
    fill_solid(s_display, s_count, s_cr, s_cg, s_cb, b);
    push_display_unlocked();
    xSemaphoreGive(s_mu);
    vTaskDelay(pdMS_TO_TICKS(step_ms));
  }
}

bool al_light_seq_accept(uint32_t seq) {
  if (seq == 0) {
    return true;
  }
  if (s_have_seq && !al_seq_newer((uint16_t)seq, s_seq, true) &&
      (uint16_t)seq != s_seq) {
    s_stats.dropped_seq++;
    s_drop_reason = "old_seq";
    return false;
  }
  s_seq = (uint16_t)seq;
  s_have_seq = true;
  return true;
}

void al_light_set_power(bool on, uint32_t seq) {
  if (!al_light_seq_accept(seq)) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_power = on;
  s_mode = on ? AL_MODE_HOME : AL_MODE_OFF;
  s_streaming = false;
  s_cal_n = 0;
  s_home.power = on ? 1 : 0;
  s_home.bri = s_bri;
  s_home.r = s_cr;
  s_home.g = s_cg;
  s_home.b = s_cb;
  if (!on) {
    snap_off_unlocked();
    push_display_unlocked();
  } else {
    home_target_unlocked();
  }
  xSemaphoreGive(s_mu);
  al_nvs_mark_home_dirty(&s_home);
}

void al_light_set_brightness(uint8_t bri_0_100, uint32_t seq) {
  if (!al_light_seq_accept(seq)) {
    return;
  }
  if (bri_0_100 > 100) {
    bri_0_100 = 100;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_bri = bri_0_100;
  s_home.bri = s_bri;
  if (!s_streaming) {
    home_target_unlocked();
  }
  xSemaphoreGive(s_mu);
  al_nvs_mark_home_dirty(&s_home);
}

void al_light_set_color(uint8_t r, uint8_t g, uint8_t b, uint32_t seq) {
  if (!al_light_seq_accept(seq)) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_cr = r;
  s_cg = g;
  s_cb = b;
  s_power = true;
  s_mode = AL_MODE_HOME;
  s_streaming = false;
  s_cal_n = 0;
  s_home.power = 1;
  s_home.r = r;
  s_home.g = g;
  s_home.b = b;
  home_target_unlocked();
  xSemaphoreGive(s_mu);
  al_nvs_mark_home_dirty(&s_home);
  al_stream_rx_invalidate_baseline();
}

void al_light_set_mode(al_mode_t mode, uint32_t seq) {
  if (!al_light_seq_accept(seq)) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_mode = mode;
  if (mode == AL_MODE_OFF) {
    snap_off_unlocked();
    push_display_unlocked();
  } else if (mode == AL_MODE_HOME) {
    s_streaming = false;
    home_target_unlocked();
  }
  xSemaphoreGive(s_mu);
}

void al_light_identify(void) {
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_identify_until = esp_timer_get_time() + 400000;
  xSemaphoreGive(s_mu);
}

void al_light_calibrate(uint16_t n) {
  xSemaphoreTake(s_mu, portMAX_DELAY);
  if (n < 1) {
    s_cal_n = 0;
    s_calib = false;
    s_calib_until_us = 0;
    s_override = false;
    s_wizard_from_stream = false;
    s_streaming = false;
    s_static_hold = false;
    home_target_unlocked();
    xSemaphoreGive(s_mu);
    al_stream_rx_invalidate_baseline();
    return;
  }
  if (n > AL_LED_MAX) {
    n = AL_LED_MAX;
  }
  s_cal_n = n;
  s_calib = true;
  s_override = true;
  s_wizard_from_stream = true;
  s_streaming = true;
  s_static_hold = true;
  s_calib_until_us = esp_timer_get_time() + (AL_WIZARD_LEASE_MS * 1000LL);
  memset(s_target, 0, sizeof(s_target));
  uint16_t i = (uint16_t)(n - 1);
  s_target[i * 3 + 0] = 255;
  s_target[i * 3 + 1] = 255;
  s_target[i * 3 + 2] = 255;
  if (n > s_count) {
    s_count = n;
  }
  xSemaphoreGive(s_mu);
}

bool al_light_power(void) { return s_power; }
uint8_t al_light_brightness(void) { return s_bri; }
al_mode_t al_light_mode(void) { return s_mode; }

void al_light_color(uint8_t *r, uint8_t *g, uint8_t *b) {
  *r = s_cr;
  *g = s_cg;
  *b = s_cb;
}

void al_light_note_crc_err(void) { s_stats.crc_err++; }

void al_light_note_drop(const char *reason) {
  if (reason && reason[0]) {
    s_drop_reason = reason;
  }
}

bool al_light_wizard_lease_active(void) {
  int64_t now = esp_timer_get_time();
  return s_calib && s_calib_until_us && now <= s_calib_until_us;
}

static void refresh_rx_fps_unlocked(int64_t now) {
  if (!s_rx_window_us) {
    s_stats.rx_fps = 0;
    return;
  }
  if (now - s_rx_window_us >= 1000000) {
    s_stats.rx_fps = s_rx_count;
    s_rx_count = 0;
    s_rx_window_us = now;
  }
  if (s_last_stream_us && (now - s_last_stream_us) > 1000000) {
    s_stats.rx_fps = 0;
  }
}

void al_light_submit_stream(const uint8_t *rgb, uint16_t count, uint16_t offset,
                            uint16_t seq, uint8_t flags) {
  if (!rgb || count == 0) {
    al_light_note_drop("bad_led_count");
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  int64_t now = esp_timer_get_time();
  if (s_calib && s_calib_until_us && now > s_calib_until_us) {
    s_calib = false;
    s_cal_n = 0;
    s_override = false;
    s_wizard_from_stream = false;
    s_calib_until_us = 0;
  }
  const bool calib_frame = (flags & AL_FLAG_CALIB_SINGLE) != 0;
  const bool wizard_fresh = s_calib && s_calib_until_us && now <= s_calib_until_us;
  if (wizard_fresh && !calib_frame) {
    s_drop_reason = "owner_blocked";
    xSemaphoreGive(s_mu);
    return;
  }
  xSemaphoreGive(s_mu);
  if (!al_light_seq_accept(seq)) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  now = esp_timer_get_time();
  if (calib_frame) {
    s_calib = true;
    s_override = true;
    s_wizard_from_stream = true;
    s_cal_n = 0;
    s_calib_until_us = now + (AL_WIZARD_LEASE_MS * 1000LL);
  } else {
    s_cal_n = 0;
    s_calib = false;
    s_override = false;
    s_wizard_from_stream = false;
    s_calib_until_us = 0;
  }
  if (offset == 0 && count <= AL_LED_MAX) {
    if (count != s_count && count >= 1 && !calib_frame) {
      s_count = count;
    } else if (calib_frame && count > s_count) {
      s_count = count;
    }
  }
  if (offset >= s_count) {
    xSemaphoreGive(s_mu);
    return;
  }
  uint16_t n = count;
  if ((uint32_t)offset + n > s_count) {
    n = (uint16_t)(s_count - offset);
  }
  memcpy(s_target + offset * 3, rgb, n * 3);
  if (offset == 0 && n < s_count) {
    memset(s_target + n * 3, 0, (size_t)(s_count - n) * 3);
  }
  if (!s_streaming) {
    memcpy(s_display, s_target, (size_t)s_count * 3);
  }
  now = esp_timer_get_time();
  if (s_last_stream_us) {
    uint32_t gap = (uint32_t)((now - s_last_stream_us) / 1000);
    if (gap <= AL_STREAM_HOLD_MS && gap > s_stats.max_gap_ms) {
      s_stats.max_gap_ms = gap;
    }
    if (gap > 120) {
      s_returning = true;
    }
  }
  s_last_stream_us = now;
  s_streaming = true;
  s_mode = AL_MODE_STREAM;
  s_flags = flags;
  s_static_hold = calib_frame || (flags & AL_FLAG_STATIC_HOLD) != 0;
  s_rx_count++;
  s_stats.accepted_frames++;
  s_drop_reason = "none";
  if (!s_rx_window_us) {
    s_rx_window_us = now;
  } else if (now - s_rx_window_us >= 1000000) {
    s_stats.rx_fps = s_rx_count;
    s_rx_count = 0;
    s_rx_window_us = now;
  }
  xSemaphoreGive(s_mu);
}

void al_light_stream_rgb(const uint8_t *rgb, uint16_t count, uint16_t offset) {
  al_light_submit_stream(rgb, count, offset, 0, 0);
}

void al_light_stream_tick(void) {
  /* Concealment lives in the render task. */
}

bool al_light_streaming(void) { return s_streaming; }

void al_light_stats(al_light_stats_t *out) {
  if (!out) {
    return;
  }
  xSemaphoreTake(s_mu, portMAX_DELAY);
  int64_t now = esp_timer_get_time();
  refresh_rx_fps_unlocked(now);
  *out = s_stats;
  out->last_drop_reason = s_drop_reason ? s_drop_reason : "none";
  if (s_calib && s_calib_until_us && now <= s_calib_until_us) {
    out->active_owner = "wizard";
  } else if (s_streaming) {
    out->active_owner = "stream";
  } else if (s_override) {
    out->active_owner = "manual";
  } else {
    out->active_owner = "home";
  }
  out->last_led0_r = s_display[0];
  out->last_led0_g = s_display[1];
  out->last_led0_b = s_display[2];
  xSemaphoreGive(s_mu);
}

void al_light_apply_home(const al_home_state_t *st, bool persist) {
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_home = *st;
  s_power = st->power;
  s_bri = st->bri;
  s_cr = st->r;
  s_cg = st->g;
  s_cb = st->b;
  s_streaming = false;
  s_cal_n = 0;
  s_mode = st->power ? AL_MODE_HOME : AL_MODE_OFF;
  if (!st->power) {
    snap_off_unlocked();
    push_display_unlocked();
  } else {
    home_target_unlocked();
  }
  xSemaphoreGive(s_mu);
  if (persist) {
    al_nvs_mark_home_dirty(&s_home);
  }
}

void al_light_snapshot_home(al_home_state_t *out) { *out = s_home; }

void al_light_render(void) { render_once(); }

void al_light_set_manual_override(bool on) {
  xSemaphoreTake(s_mu, portMAX_DELAY);
  s_override = on;
  if (!on) {
    s_calib = false;
    s_cal_n = 0;
    s_calib_until_us = 0;
  }
  xSemaphoreGive(s_mu);
}
bool al_light_manual_override(void) { return s_override; }
const char *al_light_backend(void) { return s_backend; }
