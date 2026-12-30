#pragma once

#include <stdint.h>

#include "light_model.h"

void host_light_reset(void);
const uint8_t *host_light_rgb(void);
uint16_t host_light_count(void);
