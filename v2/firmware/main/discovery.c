#include "discovery.h"

#include <stdio.h>
#include <string.h>

#include "al_config.h"
#include "device_id.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "light_model.h"
#include "lwip/sockets.h"
#include "mdns.h"
#include "wifi_mgr.h"

static const char *TAG = "al_disc";
static bool s_mdns;
static TaskHandle_t s_beacon;

static void start_mdns(void) {
  if (s_mdns) {
    mdns_free();
    s_mdns = false;
  }
  if (mdns_init() != ESP_OK) {
    ESP_LOGW(TAG, "mdns_init failed");
    return;
  }
  char host[32];
  snprintf(host, sizeof(host), "%s", al_device_id());
  mdns_hostname_set(host);
  mdns_instance_name_set("AmbiLight V2");
  mdns_txt_item_t txt[] = {
      {"id", al_device_id()},
      {"legacy", al_legacy_id()},
      {"fw", AL_FW_VERSION},
      {"proto", "v2"},
  };
  mdns_service_add(NULL, "_ambilight-v2", "_udp", AL_UDP_BEACON_PORT, txt, 4);
  mdns_service_add(NULL, "_http", "_tcp", 80, NULL, 0);
  s_mdns = true;
  ESP_LOGI(TAG, "mDNS %s.local _ambilight-v2._udp", host);
}

static void beacon_task(void *arg) {
  (void)arg;
  int sock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
  if (sock < 0) {
    vTaskDelete(NULL);
    return;
  }
  int yes = 1;
  setsockopt(sock, SOL_SOCKET, SO_BROADCAST, &yes, sizeof(yes));
  struct sockaddr_in dest = {0};
  dest.sin_family = AF_INET;
  dest.sin_port = htons(AL_UDP_BEACON_PORT);
  dest.sin_addr.s_addr = htonl(INADDR_BROADCAST);

  while (1) {
    if (al_wifi_got_ip()) {
      char ip[16];
      al_wifi_ip_str(ip, sizeof(ip));
      char msg[160];
      int n = snprintf(msg, sizeof(msg), "ALV2|%s|%s|%s|%u|%s|%d",
                       al_device_id(), al_legacy_id(), AL_FW_VERSION,
                       (unsigned)al_light_led_count(), ip, al_wifi_rssi());
      if (n > 0) {
        sendto(sock, msg, (size_t)n, 0, (struct sockaddr *)&dest, sizeof(dest));
      }
    }
    vTaskDelay(pdMS_TO_TICKS(2000));
  }
}

void al_discovery_start(void) {
  xTaskCreate(beacon_task, "al_beacon", 3072, NULL, 3, &s_beacon);
}

void al_discovery_on_got_ip(void) { start_mdns(); }
