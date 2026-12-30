#include "device_id.h"

#include <stdio.h>
#include <string.h>

#include "esp_mac.h"

static char s_id[16];
static char s_legacy[12];
static uint8_t s_mac[6];

void al_device_id_init(void) {
  memset(s_mac, 0, sizeof(s_mac));
  if (esp_efuse_mac_get_default(s_mac) != ESP_OK) {
    esp_read_mac(s_mac, ESP_MAC_WIFI_STA);
  }
  snprintf(s_id, sizeof(s_id), "al-%02x%02x%02x%02x", s_mac[2], s_mac[3],
           s_mac[4], s_mac[5]);
  snprintf(s_legacy, sizeof(s_legacy), "AF%02X%02X%02X", s_mac[3], s_mac[4],
           s_mac[5]);
}

const char *al_device_id(void) { return s_id; }
const char *al_legacy_id(void) { return s_legacy; }

void al_mac_bytes(uint8_t out[6]) { memcpy(out, s_mac, 6); }
