#include "al_config.h"
#include "device_id.h"
#include "discovery.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_task_wdt.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "light_model.h"
#include "mqtt_bridge.h"
#include "nvs_store.h"
#include "ota_health.h"
#include "stream_rx.h"
#include "stream_udp.h"
#include "usb_link.h"
#include "wifi_mgr.h"

static const char *TAG = "al_main";

static void housekeep_task(void *arg) {
  (void)arg;
  int ticks = 0;
  while (1) {
    al_nvs_flush_if_due();
    al_light_stream_tick();
    if (al_mqtt_connected() && (ticks % 10) == 0) {
      al_mqtt_publish_home();
    }
    ticks++;
    vTaskDelay(pdMS_TO_TICKS(200));
  }
}

void app_main(void) {
  ESP_LOGI(TAG, "AmbiLight V2 %s", AL_FW_VERSION);
  al_ota_health_on_boot();
  al_device_id_init();
  ESP_LOGI(TAG, "device_id=%s legacy=%s reset=%d", al_device_id(),
           al_legacy_id(), (int)esp_reset_reason());

  al_nvs_init();
  al_nvs_migrate_legacy_if_needed();

  int32_t boots = al_nvs_boot_count_on_start();
  if (boots >= AL_SAFE_MODE_RESETS) {
    ESP_LOGW(TAG, "boot-loop detect count=%ld → safe mode", (long)boots);
    al_safe_mode_set(true);
  }

  uint16_t leds = al_nvs_get_led_count();
  al_light_init(leds);
  al_light_boot_clear();

  vTaskDelay(pdMS_TO_TICKS(AL_BOOT_SETTLE_MS));
  al_light_boot_fade(AL_BOOT_FADE_MS, al_safe_mode());
  al_light_start_render();
  al_stream_rx_init();

  al_usb_start();
  al_wifi_start();
  al_discovery_start();
  al_stream_udp_start();

  xTaskCreate(housekeep_task, "al_hk", 3072, NULL, 3, NULL);

  /* Mark healthy after init path completed; rollback timer is 60 s. */
  vTaskDelay(pdMS_TO_TICKS(1500));
  al_ota_health_mark_ok();
  ESP_LOGI(TAG, "boot healthy id=%s leds=%u safe=%d", al_device_id(),
           (unsigned)leds, (int)al_safe_mode());
}
