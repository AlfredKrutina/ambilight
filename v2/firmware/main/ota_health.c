#include "ota_health.h"

#include "al_config.h"
#include "esp_log.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "nvs_store.h"

static const char *TAG = "al_ota";
static bool s_pending;
static bool s_marked;
static bool s_safe;
static esp_timer_handle_t s_timer;

static void rollback_timer_cb(void *arg) {
  (void)arg;
  if (s_marked) {
    return;
  }
  ESP_LOGE(TAG, "boot not marked healthy within %d ms; restarting for rollback",
           AL_HEALTHY_TIMEOUT_MS);
  al_nvs_flush_now();
  esp_restart();
}

void al_ota_health_on_boot(void) {
  const esp_partition_t *running = esp_ota_get_running_partition();
  esp_ota_img_states_t st = ESP_OTA_IMG_UNDEFINED;
  if (running && esp_ota_get_state_partition(running, &st) == ESP_OK &&
      st == ESP_OTA_IMG_PENDING_VERIFY) {
    s_pending = true;
    ESP_LOGW(TAG, "OTA image pending verify");
  }
  const esp_timer_create_args_t args = {
      .callback = rollback_timer_cb,
      .name = "ota_rb",
  };
  if (esp_timer_create(&args, &s_timer) == ESP_OK) {
    esp_timer_start_once(s_timer, (uint64_t)AL_HEALTHY_TIMEOUT_MS * 1000ULL);
  }
}

void al_ota_health_mark_ok(void) {
  if (s_marked) {
    return;
  }
  s_marked = true;
  if (s_timer) {
    esp_timer_stop(s_timer);
  }
  if (s_pending) {
    esp_err_t err = esp_ota_mark_app_valid_cancel_rollback();
    ESP_LOGI(TAG, "mark app valid → %s", esp_err_to_name(err));
    s_pending = false;
  }
  al_nvs_boot_count_mark_healthy();
}

bool al_ota_health_pending(void) { return s_pending; }

bool al_safe_mode(void) { return s_safe; }

void al_safe_mode_set(bool on) { s_safe = on; }
