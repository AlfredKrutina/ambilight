#pragma once

#include <stdbool.h>
#include <stdint.h>

#include "nvs_store.h"

typedef enum {
  AL_MODE_HOME = 0,
  AL_MODE_STREAM = 1,
  AL_MODE_EFFECT = 2,
  AL_MODE_OFF = 3,
} al_mode_t;

typedef struct {
  uint32_t rx_fps;
  uint32_t accepted_frames;
  uint32_t dropped_seq;
  uint32_t crc_err;
  uint32_t late_frames;
  uint32_t max_gap_ms;
  const char *last_drop_reason;
  const char *active_owner;
  uint8_t last_led0_r;
  uint8_t last_led0_g;
  uint8_t last_led0_b;
} al_light_stats_t;

void al_light_init(uint16_t led_count);
void al_light_start_render(void);
void al_light_set_led_count(uint16_t n);
uint16_t al_light_led_count(void);

void al_light_boot_clear(void);
void al_light_boot_fade(uint32_t duration_ms, bool safe_mode);

void al_light_set_power(bool on, uint32_t seq);
void al_light_set_brightness(uint8_t bri_0_100, uint32_t seq);
void al_light_set_color(uint8_t r, uint8_t g, uint8_t b, uint32_t seq);
void al_light_set_mode(al_mode_t mode, uint32_t seq);
void al_light_identify(void);
void al_light_calibrate(uint16_t n);

bool al_light_power(void);
uint8_t al_light_brightness(void);
al_mode_t al_light_mode(void);
void al_light_color(uint8_t *r, uint8_t *g, uint8_t *b);

bool al_light_seq_accept(uint32_t seq);

void al_light_submit_stream(const uint8_t *rgb, uint16_t count, uint16_t offset,
                            uint16_t seq, uint8_t flags);
void al_light_note_crc_err(void);
void al_light_note_drop(const char *reason);
bool al_light_wizard_lease_active(void);
void al_light_stream_rgb(const uint8_t *rgb, uint16_t count, uint16_t offset);
void al_light_stream_tick(void);
bool al_light_streaming(void);
void al_light_stats(al_light_stats_t *out);

void al_light_apply_home(const al_home_state_t *st, bool persist);
void al_light_snapshot_home(al_home_state_t *out);
void al_light_render(void);
void al_light_set_manual_override(bool on);
bool al_light_manual_override(void);
const char *al_light_backend(void);
