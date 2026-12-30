#include <stdio.h>
#include <string.h>

#include "../main/stream_proto.h"

static int g_fail;

static void expect(int cond, const char *msg) {
  if (!cond) {
    fprintf(stderr, "FAIL: %s\n", msg);
    g_fail++;
  }
}

static size_t encode_full(uint8_t *out, uint8_t flags, uint16_t seq, uint16_t leds,
                          const uint8_t *rgb) {
  out[0] = 'A';
  out[1] = 'L';
  out[2] = 2;
  out[3] = flags;
  out[4] = (uint8_t)(seq >> 8);
  out[5] = (uint8_t)seq;
  out[6] = (uint8_t)(leds >> 8);
  out[7] = (uint8_t)leds;
  out[8] = 0;
  out[9] = 0;
  out[10] = (uint8_t)(leds >> 8);
  out[11] = (uint8_t)leds;
  memcpy(out + 12, rgb, (size_t)leds * 3);
  uint16_t crc = al_crc16(out, 12 + (size_t)leds * 3);
  out[12 + leds * 3] = (uint8_t)(crc >> 8);
  out[13 + leds * 3] = (uint8_t)crc;
  return 14 + (size_t)leds * 3;
}

static size_t cobs_encode(const uint8_t *in, size_t n, uint8_t *out) {
  size_t code_idx = 0;
  out[0] = 0;
  uint8_t code = 1;
  size_t o = 1;
  for (size_t i = 0; i < n; i++) {
    if (in[i] == 0) {
      out[code_idx] = code;
      code_idx = o++;
      out[code_idx] = 0;
      code = 1;
    } else {
      out[o++] = in[i];
      code++;
      if (code == 0xFF) {
        out[code_idx] = code;
        code_idx = o++;
        out[code_idx] = 0;
        code = 1;
      }
    }
  }
  out[code_idx] = code;
  out[o++] = 0;
  return o;
}

int main(void) {
  uint8_t rgb[12] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12};
  uint8_t frame[64];
  size_t n = encode_full(frame, AL_FLAG_FULL, 7, 4, rgb);
  al_frame_t fr;
  expect(al_proto_decode(frame, n, &fr), "decode FULL");
  expect(fr.seq == 7 && fr.led_count == 4 && fr.chunk == 4, "FULL header BE");
  uint8_t out[12];
  expect(al_expand_rgb(&fr, NULL, out, 4), "expand FULL");
  expect(memcmp(out, rgb, 12) == 0, "FULL rgb");

  frame[n - 1] ^= 0xFF;
  expect(al_proto_decode_ex(frame, n, &fr) == AL_DEC_BAD_CRC, "bad crc");
  frame[n - 1] ^= 0xFF;

  uint8_t cobs[80];
  uint8_t decoded[64];
  size_t cn = cobs_encode(frame, n, cobs);
  expect(cobs[cn - 1] == 0, "cobs terminator");
  size_t dn = al_cobs_decode(cobs, cn - 1, decoded, sizeof(decoded));
  expect(dn == n && memcmp(decoded, frame, n) == 0, "cobs roundtrip");

  uint8_t half_payload[6] = {10, 20, 30, 40, 50, 60};
  uint8_t half[32];
  half[0] = 'A';
  half[1] = 'L';
  half[2] = 2;
  half[3] = AL_FLAG_HALF_RES;
  half[4] = 0;
  half[5] = 8;
  half[6] = 0;
  half[7] = 4;
  half[8] = 0;
  half[9] = 0;
  half[10] = 0;
  half[11] = 4;
  memcpy(half + 12, half_payload, 6);
  uint16_t crc = al_crc16(half, 18);
  half[18] = (uint8_t)(crc >> 8);
  half[19] = (uint8_t)crc;
  expect(al_proto_decode(half, 20, &fr), "decode HALF_RES");
  expect(al_expand_rgb(&fr, NULL, out, 4), "expand HALF_RES");
  expect(out[0] == 10 && out[3] == 25 && out[6] == 40, "HALF_RES even/odd");

  uint8_t prev[12];
  memcpy(prev, rgb, 12);
  uint8_t delta_payload[4] = {12, 1}; /* 12 bytes of +1, but count max 255 */
  uint8_t delta[32];
  delta[0] = 'A';
  delta[1] = 'L';
  delta[2] = 2;
  delta[3] = AL_FLAG_DELTA_RLE;
  delta[4] = 0;
  delta[5] = 9;
  delta[6] = 0;
  delta[7] = 4;
  delta[8] = 0;
  delta[9] = 0;
  delta[10] = 0;
  delta[11] = 4;
  delta[12] = 12;
  delta[13] = 1;
  crc = al_crc16(delta, 14);
  delta[14] = (uint8_t)(crc >> 8);
  delta[15] = (uint8_t)crc;
  expect(al_proto_decode(delta, 16, &fr), "decode DELTA_RLE");
  expect(al_expand_rgb(&fr, prev, out, 4), "expand DELTA_RLE");
  expect(out[0] == 2 && out[11] == 13, "DELTA wrap add");

  al_frag_t frag;
  al_frag_reset(&frag);
  uint8_t part[32];
  part[0] = 'A';
  part[1] = 'L';
  part[2] = 2;
  part[3] = AL_FLAG_FULL;
  part[4] = 0;
  part[5] = 3;
  part[6] = 0;
  part[7] = 4;
  part[8] = 0;
  part[9] = 0;
  part[10] = 0;
  part[11] = 2;
  memcpy(part + 12, rgb, 6);
  crc = al_crc16(part, 18);
  part[18] = (uint8_t)(crc >> 8);
  part[19] = (uint8_t)crc;
  expect(al_proto_decode(part, 20, &fr), "decode frag0");
  expect(!al_frag_push(&frag, &fr), "frag incomplete");
  part[8] = 0;
  part[9] = 2;
  memcpy(part + 12, rgb + 6, 6);
  crc = al_crc16(part, 18);
  part[18] = (uint8_t)(crc >> 8);
  part[19] = (uint8_t)crc;
  expect(al_proto_decode(part, 20, &fr), "decode frag1");
  expect(al_frag_push(&frag, &fr), "frag complete");
  expect(memcmp(frag.buf, rgb, 12) == 0, "frag rgb");

  expect(al_seq_newer(8, 7, true), "seq newer");
  expect(!al_seq_newer(7, 7, true), "seq same");

  (void)delta_payload;
  if (g_fail) {
    fprintf(stderr, "%d checks failed\n", g_fail);
    return 1;
  }
  printf("parser host tests passed\n");
  return 0;
}
