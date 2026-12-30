#pragma once

#include <stddef.h>
#include <stdint.h>

typedef enum {
  AL_RX_UDP = 0,
  AL_RX_USB = 1,
} al_rx_src_t;

void al_stream_rx_init(void);
void al_stream_rx_invalidate_baseline(void);
/* Decode one V2.2 datagram / COBS payload and submit to the render model. */
void al_stream_rx_bytes(const uint8_t *buf, size_t len, al_rx_src_t src);
