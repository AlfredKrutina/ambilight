#include "stream_proto.h"

#include <string.h>

#include "al_config.h"

uint16_t al_crc16(const uint8_t *data, size_t len) {
  uint16_t crc = 0xFFFF;
  for (size_t i = 0; i < len; i++) {
    crc ^= (uint16_t)data[i] << 8;
    for (int b = 0; b < 8; b++) {
      if (crc & 0x8000) {
        crc = (uint16_t)((crc << 1) ^ 0x1021);
      } else {
        crc = (uint16_t)(crc << 1);
      }
    }
  }
  return crc;
}

static int encoding_bits(uint8_t flags) {
  int n = 0;
  if (flags & AL_FLAG_FULL) {
    n++;
  }
  if (flags & AL_FLAG_DELTA_RLE) {
    n++;
  }
  if (flags & AL_FLAG_HALF_RES) {
    n++;
  }
  return n;
}

al_dec_err_t al_proto_decode_ex(const uint8_t *buf, size_t len, al_frame_t *out) {
  if (!buf || !out || len < AL_PROTO_HEADER + AL_PROTO_CRC) {
    return AL_DEC_BAD_LEN;
  }
  if (buf[0] != 'A' || buf[1] != 'L' || buf[2] != AL_PROTO_VERSION) {
    return AL_DEC_BAD_LEN;
  }
  uint16_t chunk = (uint16_t)(((uint16_t)buf[10] << 8) | buf[11]);
  uint8_t flags = buf[3];
  if (encoding_bits(flags) > 1) {
    return AL_DEC_BAD_LEN;
  }
  bool compressed = (flags & (AL_FLAG_DELTA_RLE | AL_FLAG_HALF_RES)) != 0;
  size_t payload_len = len - AL_PROTO_HEADER - AL_PROTO_CRC;
  size_t need = AL_PROTO_HEADER + (size_t)chunk * 3 + AL_PROTO_CRC;
  if (!compressed && len != need) {
    return AL_DEC_BAD_LEN;
  }
  if (compressed && payload_len == 0) {
    return AL_DEC_BAD_LEN;
  }
  uint16_t got = (uint16_t)(((uint16_t)buf[len - 2] << 8) | buf[len - 1]);
  if (al_crc16(buf, len - 2) != got) {
    return AL_DEC_BAD_CRC;
  }
  uint16_t led_count = (uint16_t)(((uint16_t)buf[6] << 8) | buf[7]);
  uint16_t offset = (uint16_t)(((uint16_t)buf[8] << 8) | buf[9]);
  if (led_count < 1 || led_count > AL_LED_MAX) {
    return AL_DEC_BAD_LED_COUNT;
  }
  if ((uint32_t)offset + chunk > led_count) {
    return AL_DEC_BAD_LEN;
  }
  if (compressed && (offset != 0 || (chunk != 0 && chunk != led_count))) {
    return AL_DEC_BAD_LEN;
  }
  out->flags = flags;
  out->seq = (uint16_t)(((uint16_t)buf[4] << 8) | buf[5]);
  out->led_count = led_count;
  out->offset = offset;
  out->chunk = chunk;
  out->payload_len = (uint16_t)payload_len;
  out->rgb = buf + AL_PROTO_HEADER;
  return AL_DEC_OK;
}

bool al_proto_decode(const uint8_t *buf, size_t len, al_frame_t *out) {
  return al_proto_decode_ex(buf, len, out) == AL_DEC_OK;
}

bool al_expand_rgb(const al_frame_t *fr, const uint8_t *prev, uint8_t *out, uint16_t out_leds) {
  if (!fr || !out || fr->led_count < 1 || fr->led_count > out_leds) {
    return false;
  }
  uint16_t expect = (uint16_t)(fr->led_count * 3);
  if (fr->flags & AL_FLAG_DELTA_RLE) {
    if (!prev || (fr->payload_len % 2) != 0) {
      return false;
    }
    uint16_t o = 0;
    for (uint16_t i = 0; i + 1 < fr->payload_len; i += 2) {
      uint8_t n = fr->rgb[i];
      uint8_t v = fr->rgb[i + 1];
      if (n == 0 || (uint16_t)(o + n) > expect) {
        return false;
      }
      for (uint8_t k = 0; k < n; k++) {
        out[o] = (uint8_t)(prev[o] + v);
        o++;
      }
    }
    return o == expect;
  }
  if (fr->flags & AL_FLAG_HALF_RES) {
    if (fr->payload_len < 3 || (fr->payload_len % 3) != 0) {
      return false;
    }
    uint16_t samples = (uint16_t)(fr->payload_len / 3);
    uint16_t need = (uint16_t)((fr->led_count + 1) / 2);
    if (samples != need) {
      return false;
    }
    for (uint16_t led = 0; led < fr->led_count; led++) {
      uint16_t a = (uint16_t)(led / 2);
      uint16_t b = (uint16_t)((led + 1) / 2);
      if (a >= samples) {
        a = (uint16_t)(samples - 1);
      }
      if (b >= samples) {
        b = (uint16_t)(samples - 1);
      }
      for (int c = 0; c < 3; c++) {
        uint8_t va = fr->rgb[a * 3 + c];
        uint8_t vb = fr->rgb[b * 3 + c];
        out[led * 3 + c] = (led & 1) ? (uint8_t)(((uint16_t)va + vb) / 2) : va;
      }
    }
    return true;
  }
  if (fr->offset != 0 || fr->chunk != fr->led_count || fr->payload_len != expect) {
    return false;
  }
  memcpy(out, fr->rgb, expect);
  return true;
}

bool al_seq_newer(uint16_t seq, uint16_t last, bool have) {
  if (!have) {
    return true;
  }
  return seq != last && (uint16_t)(seq - last) < 0x8000;
}

size_t al_cobs_decode(const uint8_t *in, size_t in_len, uint8_t *out, size_t out_max) {
  if (!in || !out || in_len == 0) {
    return 0;
  }
  size_t i = 0;
  size_t o = 0;
  while (i < in_len) {
    uint8_t code = in[i++];
    if (code == 0) {
      return 0;
    }
    size_t copy = (size_t)code - 1;
    if (i + copy > in_len || o + copy > out_max) {
      return 0;
    }
    memcpy(out + o, in + i, copy);
    i += copy;
    o += copy;
    if (code != 0xFF && i < in_len) {
      if (o >= out_max) {
        return 0;
      }
      out[o++] = 0;
    }
  }
  return o;
}

void al_frag_reset(al_frag_t *f) {
  if (!f) {
    return;
  }
  f->have = false;
  f->seq = 0;
  f->led_count = 0;
  f->flags = 0;
}

bool al_frag_push(al_frag_t *f, const al_frame_t *fr) {
  if (!f || !fr || fr->led_count < 1 || fr->led_count > AL_LED_MAX) {
    return false;
  }
  if (fr->flags & (AL_FLAG_DELTA_RLE | AL_FLAG_HALF_RES)) {
    return false;
  }
  if (fr->payload_len != (uint16_t)(fr->chunk * 3) || fr->chunk < 1) {
    return false;
  }
  if (!f->have || f->seq != fr->seq || f->led_count != fr->led_count) {
    f->seq = fr->seq;
    f->led_count = fr->led_count;
    f->flags = fr->flags;
    memset(f->buf, 0, sizeof(f->buf));
    memset(f->got, 0, sizeof(f->got));
    f->have = true;
  }
  if ((uint32_t)fr->offset + fr->chunk > f->led_count) {
    return false;
  }
  memcpy(f->buf + fr->offset * 3, fr->rgb, (size_t)fr->chunk * 3);
  for (uint16_t i = 0; i < fr->chunk; i++) {
    f->got[fr->offset + i] = 1;
  }
  for (uint16_t i = 0; i < f->led_count; i++) {
    if (!f->got[i]) {
      return false;
    }
  }
  f->have = false;
  return true;
}
