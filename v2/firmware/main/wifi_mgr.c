#include "wifi_mgr.h"

#include <stdio.h>
#include <string.h>

#include "al_config.h"
#include "discovery.h"
#include "esp_event.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"
#include "mqtt_bridge.h"
#include "nvs_store.h"
#include "ws_ctrl.h"

static const char *TAG = "al_wifi";
static EventGroupHandle_t s_bits;
#define BIT_GOT_IP BIT0
static int s_fails;
static volatile bool s_got_ip;
static char s_ip[16];
static TaskHandle_t s_reconn;
static char s_ssid[33];
static char s_pass[65];

static uint32_t backoff_ms(int fails) {
  static const uint32_t table[] = {AL_WIFI_BACKOFF_MS_0, AL_WIFI_BACKOFF_MS_1,
                                   AL_WIFI_BACKOFF_MS_2, AL_WIFI_BACKOFF_MS_3,
                                   AL_WIFI_BACKOFF_MS_4};
  int idx = fails;
  if (idx < 0) {
    idx = 0;
  }
  if (idx > 4) {
    idx = 4;
  }
  uint32_t base = table[idx];
  uint32_t jitter = esp_random() % (base / 4 + 1);
  return base + jitter;
}

static void reconn_task(void *arg) {
  (void)arg;
  while (1) {
    ulTaskNotifyTake(pdTRUE, portMAX_DELAY);
    if (s_got_ip || s_ssid[0] == '\0') {
      continue;
    }
    uint32_t wait = backoff_ms(s_fails);
    ESP_LOGW(TAG, "STA reconnect in %u ms (fail=%d)", (unsigned)wait, s_fails);
    vTaskDelay(pdMS_TO_TICKS(wait));
    if (s_got_ip) {
      continue;
    }
    if (s_fails > 0 && (s_fails % AL_WIFI_STACK_RESET_FAILS) == 0) {
      ESP_LOGW(TAG, "Wi-Fi stack reset after %d fails", s_fails);
      esp_wifi_stop();
      vTaskDelay(pdMS_TO_TICKS(200));
      esp_wifi_start();
      esp_wifi_set_ps(WIFI_PS_NONE);
    }
    esp_wifi_connect();
  }
}

static void on_wifi(void *arg, esp_event_base_t base, int32_t id, void *data) {
  (void)arg;
  (void)data;
  if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) {
    if (s_ssid[0]) {
      esp_wifi_connect();
    }
  } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
    s_got_ip = false;
    s_ip[0] = '\0';
    xEventGroupClearBits(s_bits, BIT_GOT_IP);
    s_fails++;
    if (s_reconn) {
      xTaskNotifyGive(s_reconn);
    }
  } else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
    ip_event_got_ip_t *ev = (ip_event_got_ip_t *)data;
    snprintf(s_ip, sizeof(s_ip), IPSTR, IP2STR(&ev->ip_info.ip));
    s_got_ip = true;
    s_fails = 0;
    xEventGroupSetBits(s_bits, BIT_GOT_IP);
    ESP_LOGI(TAG, "GOT_IP %s", s_ip);
    al_discovery_on_got_ip();
    al_ws_start();
    al_mqtt_start();
  }
}

void al_wifi_start(void) {
  s_bits = xEventGroupCreate();
  ESP_ERROR_CHECK(esp_netif_init());
  ESP_ERROR_CHECK(esp_event_loop_create_default());
  esp_netif_create_default_wifi_sta();

  wifi_init_config_t cfg = WIFI_INIT_CONFIG_DEFAULT();
  ESP_ERROR_CHECK(esp_wifi_init(&cfg));
  ESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID,
                                             &on_wifi, NULL));
  ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP,
                                             &on_wifi, NULL));

  al_nvs_get_wifi(s_ssid, sizeof(s_ssid), s_pass, sizeof(s_pass));

  ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));
  wifi_config_t sta = {0};
  if (s_ssid[0]) {
    strncpy((char *)sta.sta.ssid, s_ssid, sizeof(sta.sta.ssid) - 1);
    strncpy((char *)sta.sta.password, s_pass, sizeof(sta.sta.password) - 1);
    sta.sta.threshold.authmode = WIFI_AUTH_WPA2_PSK;
  }
  ESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_STA, &sta));
  ESP_ERROR_CHECK(esp_wifi_start());
  ESP_ERROR_CHECK(esp_wifi_set_ps(WIFI_PS_NONE));

  xTaskCreate(reconn_task, "al_reconn", 3072, NULL, 4, &s_reconn);
  ESP_LOGI(TAG, "STA start ssid='%s' (no SoftAP)", s_ssid);
}

bool al_wifi_got_ip(void) { return s_got_ip; }

int al_wifi_rssi(void) {
  wifi_ap_record_t ap;
  if (esp_wifi_sta_get_ap_info(&ap) == ESP_OK) {
    return ap.rssi;
  }
  return 0;
}

void al_wifi_ip_str(char *out, int out_len) {
  snprintf(out, out_len, "%s", s_ip[0] ? s_ip : "");
}

void al_wifi_set_creds(const char *ssid, const char *pass) {
  al_nvs_set_wifi(ssid, pass);
  strncpy(s_ssid, ssid ? ssid : "", sizeof(s_ssid) - 1);
  strncpy(s_pass, pass ? pass : "", sizeof(s_pass) - 1);
  wifi_config_t sta = {0};
  strncpy((char *)sta.sta.ssid, s_ssid, sizeof(sta.sta.ssid) - 1);
  strncpy((char *)sta.sta.password, s_pass, sizeof(sta.sta.password) - 1);
  esp_wifi_set_mode(WIFI_MODE_STA);
  esp_wifi_set_config(WIFI_IF_STA, &sta);
  s_fails = 0;
  esp_wifi_disconnect();
  esp_wifi_connect();
}
