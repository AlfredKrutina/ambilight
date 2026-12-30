#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "host_light_model.h"
#include "stream_proto.h"
#include "stream_rx.h"

static uint32_t read_u32_le(const uint8_t *p) {
  return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

int main(int argc, char **argv) {
  if (argc != 2) {
    fprintf(stderr, "usage: host_parser <session.bin>\n");
    return 2;
  }
  FILE *f = fopen(argv[1], "rb");
  if (!f) {
    fprintf(stderr, "cannot open %s\n", argv[1]);
    return 2;
  }
  if (fseek(f, 0, SEEK_END) != 0) {
    fclose(f);
    return 2;
  }
  long sz = ftell(f);
  if (sz < 8) {
    fclose(f);
    fprintf(stderr, "session too short\n");
    return 2;
  }
  rewind(f);
  uint8_t *buf = (uint8_t *)malloc((size_t)sz);
  if (!buf || fread(buf, 1, (size_t)sz, f) != (size_t)sz) {
    free(buf);
    fclose(f);
    return 2;
  }
  fclose(f);

  if (memcmp(buf, "ALTS", 4) != 0) {
    free(buf);
    fprintf(stderr, "bad session magic\n");
    return 2;
  }
  uint32_t n_packets = read_u32_le(buf + 4);
  size_t off = 8;

  host_light_reset();
  al_stream_rx_init();
  al_stream_rx_invalidate_baseline();

  for (uint32_t i = 0; i < n_packets; i++) {
    if (off + 5 > (size_t)sz) {
      free(buf);
      fprintf(stderr, "truncated packet header\n");
      return 2;
    }
    uint8_t usb = buf[off];
    uint32_t len = read_u32_le(buf + off + 1);
    off += 5;
    if (off + len > (size_t)sz) {
      free(buf);
      fprintf(stderr, "truncated packet body\n");
      return 2;
    }
    const uint8_t *pkt = buf + off;
    off += len;

    if (usb) {
      const uint8_t *cobs = pkt;
      size_t cobs_len = len;
      if (cobs_len > 0 && cobs[cobs_len - 1] == 0) {
        cobs_len--;
      }
      uint8_t decoded[4096];
      size_t dn = al_cobs_decode(cobs, cobs_len, decoded, sizeof(decoded));
      if (dn == 0) {
        al_light_note_drop("cobs");
        continue;
      }
      al_stream_rx_bytes(decoded, dn, AL_RX_USB);
    } else {
      al_stream_rx_bytes(pkt, len, AL_RX_UDP);
    }
  }
  free(buf);

  al_light_stats_t st;
  al_light_stats(&st);
  uint16_t count = host_light_count();
  const uint8_t *rgb = host_light_rgb();

  printf("{\"crc_err\":%u,\"dropped_seq\":%u,\"accepted_frames\":%u,\"active_owner\":\"%s\","
         "\"last_drop_reason\":\"%s\",\"led_count\":%u,\"rgb\":[",
         st.crc_err, st.dropped_seq, st.accepted_frames,
         st.active_owner ? st.active_owner : "home",
         st.last_drop_reason ? st.last_drop_reason : "none", (unsigned)count);
  for (uint16_t i = 0; i < count; i++) {
    if (i) {
      printf(",");
    }
    printf("[%u,%u,%u]", rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2]);
  }
  printf("]}\n");
  return 0;
}
