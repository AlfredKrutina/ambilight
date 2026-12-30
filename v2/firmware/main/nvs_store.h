#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
  uint8_t power;
  uint8_t bri;
  uint8_t r;
  uint8_t g;
  uint8_t b;
} al_home_state_t;

void al_nvs_init(void);
void al_nvs_migrate_legacy_if_needed(void);

bool al_nvs_get_wifi(char *ssid, size_t ssid_len, char *pass, size_t pass_len);
void al_nvs_set_wifi(const char *ssid, const char *pass);

bool al_nvs_get_mqtt(char *uri, size_t uri_len, char *user, size_t user_len,
                     char *pass, size_t pass_len);
void al_nvs_set_mqtt(const char *uri, const char *user, const char *pass);

uint16_t al_nvs_get_led_count(void);
void al_nvs_set_led_count(uint16_t n);

void al_nvs_load_home(al_home_state_t *out);
void al_nvs_mark_home_dirty(const al_home_state_t *st);
void al_nvs_flush_if_due(void);
void al_nvs_flush_now(void);

int32_t al_nvs_boot_count_on_start(void);
void al_nvs_boot_count_mark_healthy(void);
bool al_nvs_migrated(void);
