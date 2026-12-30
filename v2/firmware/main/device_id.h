#pragma once

#include <stdint.h>

void al_device_id_init(void);
const char *al_device_id(void);
const char *al_legacy_id(void);
void al_mac_bytes(uint8_t out[6]);
