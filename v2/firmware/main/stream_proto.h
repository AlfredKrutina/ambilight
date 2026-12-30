#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define AL_PROTO_VERSION 2
#define AL_PROTO_HEADER 12
#define AL_PROTO_CRC 2
#define AL_PROTO_MAX_UDP 1200
#define AL_FLAG_STATIC_HOLD 0x01
#define AL_FLAG_CALIBRATION 0x02
#define AL_FLAG_CALIB_SINGLE 0x02
#define AL_FLAG_FAST 0x04
#define AL_FLAG_SOFT 0x08
#define AL_FLAG_RAW_LOW_LATENCY 0x10
#define AL_FLAG_FULL 0x20
#define AL_FLAG_DELTA_RLE 0x40
#define AL_FLAG_HALF_RES 0x80

typedef enum {
  AL_DEC_OK = 0,
  AL_DEC_BAD_LEN,
  AL_DEC_BAD_CRC,
  AL_DEC_BAD_LED_COUNT,
} al_dec_err_t;

typedef struct {
  uint8_t flags;
  uint16_t seq;
  uint16_t led_count;
  uint16_t offset;
  uint16_t chunk;
  uint16_t payload_len;
  const uint8_t *rgb;
} al_frame_t;

bool al_expand_rgb(const al_frame_t *fr, const uint8_t *prev, uint8_t *out, uint16_t out_leds);

uint16_t al_crc16(const uint8_t *data, size_t len);
bool al_proto_decode(const uint8_t *buf, size_t len, al_frame_t *out);
al_dec_err_t al_proto_decode_ex(const uint8_t *buf, size_t len, al_frame_t *out);
bool al_seq_newer(uint16_t seq, uint16_t last, bool have);

size_t al_cobs_decode(const uint8_t *in, size_t in_len, uint8_t *out, size_t out_max);

typedef struct {
  uint16_t seq;
  uint16_t led_count;
  uint8_t flags;
  bool have;
  uint8_t buf[1000 * 3];
  uint8_t got[1000];
} al_frag_t;

void al_frag_reset(al_frag_t *f);
/* Returns true when the full frame is assembled into f->buf. */
bool al_frag_push(al_frag_t *f, const al_frame_t *fr);
