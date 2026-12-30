#pragma once

#include <stdbool.h>

void al_ota_health_on_boot(void);
void al_ota_health_mark_ok(void);
bool al_ota_health_pending(void);
bool al_safe_mode(void);
void al_safe_mode_set(bool on);
