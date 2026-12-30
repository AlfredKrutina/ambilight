#include "nvs_store.h"

#include <string.h>

#include "al_config.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "nvs.h"
#include "nvs_flash.h"

static const char *TAG = "al_nvs";

static al_home_state_t s_pending_home;
static bool s_home_dirty;
static int64_t s_home_dirty_at;
static uint16_t s_pending_leds;
static bool s_leds_dirty;
static int64_t s_leds_dirty_at;
static bool s_migrated;

static bool nvs_get_str_copy(nvs_handle_t h, const char *key, char *out,
                             size_t out_len) {
  size_t need = 0;
  if (nvs_get_str(h, key, NULL, &need) != ESP_OK || need == 0 ||
      need > out_len) {
    return false;
  }
  return nvs_get_str(h, key, out, &need) == ESP_OK;
}

void al_nvs_init(void) {
  esp_err_t err = nvs_flash_init();
  if (err != ESP_OK) {
    ESP_LOGE(TAG, "nvs_flash_init failed: %s (not erasing)",
             esp_err_to_name(err));
  }
}

static void copy_legacy_str(nvs_handle_t src, nvs_handle_t dst, const char *key,
                            const char *fallback) {
  char buf[96];
  if (nvs_get_str_copy(src, key, buf, sizeof(buf))) {
    nvs_set_str(dst, key, buf);
    return;
  }
  if (fallback && nvs_get_str_copy(src, fallback, buf, sizeof(buf))) {
    nvs_set_str(dst, key, buf);
  }
}

void al_nvs_migrate_legacy_if_needed(void) {
  nvs_handle_t dst;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &dst) != ESP_OK) {
    return;
  }
  uint8_t flag = 0;
  if (nvs_get_u8(dst, "migrated", &flag) == ESP_OK && flag == 1) {
    char ssid[33] = {0};
    if (nvs_get_str_copy(dst, "ssid", ssid, sizeof(ssid)) && ssid[0] != '\0') {
      s_migrated = true;
      nvs_close(dst);
      return;
    }
    ESP_LOGW(TAG, "migrated flag set but Wi-Fi SSID missing; retry legacy copy");
  }

  nvs_handle_t src;
  if (nvs_open(AL_NVS_LEGACY_NS, NVS_READONLY, &src) != ESP_OK) {
    nvs_set_u8(dst, "migrated", 1);
    nvs_commit(dst);
    nvs_close(dst);
    s_migrated = true;
    ESP_LOGI(TAG, "no legacy NVS namespace; skip migrate");
    return;
  }

  copy_legacy_str(src, dst, "ssid", NULL);
  copy_legacy_str(src, dst, "pass", NULL);
  copy_legacy_str(src, dst, "m_uri", "mqtt_uri");
  copy_legacy_str(src, dst, "m_user", "mqtt_user");
  copy_legacy_str(src, dst, "m_pass", "mqtt_pass");

  uint16_t leds = 0;
  if (nvs_get_u16(src, "strip_max", &leds) == ESP_OK && leds >= 1 && leds <= AL_LED_MAX) {
    nvs_set_u16(dst, "led_count", leds);
  }
  uint8_t v = 0;
  if (nvs_get_u8(src, "h_pwr", &v) == ESP_OK) {
    nvs_set_u8(dst, "h_pwr", v);
  }
  if (nvs_get_u8(src, "h_bri", &v) == ESP_OK) {
    nvs_set_u8(dst, "h_bri", v);
  }
  if (nvs_get_u8(src, "h_r", &v) == ESP_OK) {
    nvs_set_u8(dst, "h_r", v);
  }
  if (nvs_get_u8(src, "h_g", &v) == ESP_OK) {
    nvs_set_u8(dst, "h_g", v);
  }
  if (nvs_get_u8(src, "h_b", &v) == ESP_OK) {
    nvs_set_u8(dst, "h_b", v);
  }

  nvs_set_u8(dst, "migrated", 1);
  nvs_commit(dst);
  nvs_close(src);
  nvs_close(dst);
  s_migrated = true;
  ESP_LOGI(TAG, "migrated legacy NVS keys from '%s' (legacy ns kept)",
           AL_NVS_LEGACY_NS);
}

bool al_nvs_migrated(void) { return s_migrated; }

bool al_nvs_get_wifi(char *ssid, size_t ssid_len, char *pass, size_t pass_len) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READONLY, &h) != ESP_OK) {
    return false;
  }
  bool ok = nvs_get_str_copy(h, "ssid", ssid, ssid_len);
  if (ok) {
    if (!nvs_get_str_copy(h, "pass", pass, pass_len)) {
      pass[0] = '\0';
    }
  }
  nvs_close(h);
  return ok && ssid[0] != '\0';
}

void al_nvs_set_wifi(const char *ssid, const char *pass) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return;
  }
  nvs_set_str(h, "ssid", ssid ? ssid : "");
  nvs_set_str(h, "pass", pass ? pass : "");
  nvs_commit(h);
  nvs_close(h);
}

bool al_nvs_get_mqtt(char *uri, size_t uri_len, char *user, size_t user_len,
                     char *pass, size_t pass_len) {
  nvs_handle_t h;
  uri[0] = user[0] = pass[0] = '\0';
  if (nvs_open(AL_NVS_NS, NVS_READONLY, &h) != ESP_OK) {
    return false;
  }
  bool ok = nvs_get_str_copy(h, "m_uri", uri, uri_len);
  nvs_get_str_copy(h, "m_user", user, user_len);
  nvs_get_str_copy(h, "m_pass", pass, pass_len);
  nvs_close(h);
  return ok && uri[0] != '\0';
}

void al_nvs_set_mqtt(const char *uri, const char *user, const char *pass) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return;
  }
  if (uri && uri[0]) {
    nvs_set_str(h, "m_uri", uri);
  }
  if (user) {
    nvs_set_str(h, "m_user", user);
  }
  if (pass) {
    nvs_set_str(h, "m_pass", pass);
  }
  nvs_commit(h);
  nvs_close(h);
}

uint16_t al_nvs_get_led_count(void) {
  nvs_handle_t h;
  uint16_t n = AL_LED_DEFAULT;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return n;
  }
  uint16_t v = 0;
  if (nvs_get_u16(h, "led_count", &v) == ESP_OK && v >= 1 && v <= AL_LED_MAX) {
    n = v;
  } else {
    nvs_set_u16(h, "led_count", n);
    nvs_commit(h);
  }
  nvs_close(h);
  return n;
}

void al_nvs_set_led_count(uint16_t n) {
  if (n < 1) {
    n = 1;
  }
  if (n > AL_LED_MAX) {
    n = AL_LED_MAX;
  }
  if (n < 1 || n > AL_LED_MAX) {
    return;
  }
  if (s_leds_dirty && s_pending_leds == n) {
    return;
  }
  s_pending_leds = n;
  s_leds_dirty = true;
  s_leds_dirty_at = esp_timer_get_time();
}

void al_nvs_load_home(al_home_state_t *out) {
  out->power = 1;
  out->bri = 40;
  out->r = 255;
  out->g = 180;
  out->b = 50;
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READONLY, &h) != ESP_OK) {
    return;
  }
  uint8_t v;
  if (nvs_get_u8(h, "h_pwr", &v) == ESP_OK) {
    out->power = v ? 1 : 0;
  }
  if (nvs_get_u8(h, "h_bri", &v) == ESP_OK) {
    out->bri = v > 100 ? 100 : v;
  }
  if (nvs_get_u8(h, "h_r", &v) == ESP_OK) {
    out->r = v;
  }
  if (nvs_get_u8(h, "h_g", &v) == ESP_OK) {
    out->g = v;
  }
  if (nvs_get_u8(h, "h_b", &v) == ESP_OK) {
    out->b = v;
  }
  nvs_close(h);
}

void al_nvs_mark_home_dirty(const al_home_state_t *st) {
  if (s_home_dirty && s_pending_home.power == st->power &&
      s_pending_home.bri == st->bri && s_pending_home.r == st->r &&
      s_pending_home.g == st->g && s_pending_home.b == st->b) {
    return;
  }
  s_pending_home = *st;
  s_home_dirty = true;
  s_home_dirty_at = esp_timer_get_time();
}

static void flush_home(void) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return;
  }
  nvs_set_u8(h, "h_pwr", s_pending_home.power);
  nvs_set_u8(h, "h_bri", s_pending_home.bri);
  nvs_set_u8(h, "h_r", s_pending_home.r);
  nvs_set_u8(h, "h_g", s_pending_home.g);
  nvs_set_u8(h, "h_b", s_pending_home.b);
  nvs_commit(h);
  nvs_close(h);
  s_home_dirty = false;
}

static void flush_leds(void) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return;
  }
  nvs_set_u16(h, "led_count", s_pending_leds);
  nvs_commit(h);
  nvs_close(h);
  s_leds_dirty = false;
}

void al_nvs_flush_if_due(void) {
  int64_t now = esp_timer_get_time();
  if (s_home_dirty &&
      (now - s_home_dirty_at) >= (AL_HOME_NVS_DEBOUNCE_MS * 1000LL)) {
    flush_home();
  }
  if (s_leds_dirty &&
      (now - s_leds_dirty_at) >= (AL_HOME_NVS_DEBOUNCE_MS * 1000LL)) {
    flush_leds();
  }
}

void al_nvs_flush_now(void) {
  if (s_home_dirty) {
    flush_home();
  }
  if (s_leds_dirty) {
    flush_leds();
  }
}

int32_t al_nvs_boot_count_on_start(void) {
  const esp_reset_reason_t reason = esp_reset_reason();
  int32_t boot_count = 0;
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return 0;
  }
  nvs_get_i32(h, "boot_count", &boot_count);
  bool crash = (reason == ESP_RST_PANIC || reason == ESP_RST_INT_WDT ||
                reason == ESP_RST_TASK_WDT || reason == ESP_RST_WDT ||
                reason == ESP_RST_BROWNOUT);
  if (crash) {
    boot_count++;
    nvs_set_i32(h, "boot_count", boot_count);
    nvs_commit(h);
  } else if (reason == ESP_RST_POWERON) {
    boot_count = 0;
    nvs_set_i32(h, "boot_count", 0);
    nvs_commit(h);
  }
  nvs_close(h);
  return boot_count;
}

void al_nvs_boot_count_mark_healthy(void) {
  nvs_handle_t h;
  if (nvs_open(AL_NVS_NS, NVS_READWRITE, &h) != ESP_OK) {
    return;
  }
  int32_t cur = 0;
  nvs_get_i32(h, "boot_count", &cur);
  if (cur != 0) {
    nvs_set_i32(h, "boot_count", 0);
    nvs_commit(h);
  }
  nvs_close(h);
}
