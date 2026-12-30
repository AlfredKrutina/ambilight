#include "stream_udp.h"

#include <string.h>

#include "al_config.h"
#include "esp_log.h"
#include "fcntl.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "light_model.h"
#include "lwip/sockets.h"
#include "stream_proto.h"
#include "stream_rx.h"
#include "usb_link.h"

static const char *TAG = "al_stream";

/* Legacy 2.0 compact frame: 'A''L' seq_hi seq_lo count_hi count_lo RGB... */
static void handle_alv2_legacy(const uint8_t *buf, int len) {
  if (len < 6) {
    al_light_note_drop("bad_len");
    return;
  }
  uint16_t seq = (uint16_t)(((uint16_t)buf[2] << 8) | buf[3]);
  uint16_t count = (uint16_t)(((uint16_t)buf[4] << 8) | buf[5]);
  if (count < 1 || count > AL_LED_MAX) {
    al_light_note_drop("bad_led_count");
    return;
  }
  if (6 + (int)count * 3 > len) {
    al_light_note_drop("bad_len");
    return;
  }
  al_light_submit_stream(buf + 6, count, 0, seq, 0);
}

static void handle_ddp(const uint8_t *buf, int len) {
  if (len < 10) {
    return;
  }
  uint32_t offset = ((uint32_t)buf[4] << 24) | ((uint32_t)buf[5] << 16) |
                    ((uint32_t)buf[6] << 8) | (uint32_t)buf[7];
  uint16_t plen = (uint16_t)(((uint16_t)buf[8] << 8) | buf[9]);
  if (10 + plen > len) {
    plen = (uint16_t)(len - 10);
  }
  if (plen < 3) {
    return;
  }
  uint16_t leds = (uint16_t)(plen / 3);
  uint16_t led_off = (uint16_t)(offset / 3);
  al_light_stream_rgb(buf + 10, leds, led_off);
}

static void dispatch(const uint8_t *buf, int n) {
  if (n >= 2 && buf[0] == 'A' && buf[1] == 'L') {
    if (n >= 3 && buf[2] == AL_PROTO_VERSION) {
      al_stream_rx_bytes(buf, (size_t)n, AL_RX_UDP);
      return;
    }
    handle_alv2_legacy(buf, n);
    return;
  }
  handle_ddp(buf, n);
}

static void stream_task(void *arg) {
  (void)arg;
  int sock = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
  if (sock < 0) {
    ESP_LOGE(TAG, "socket failed");
    vTaskDelete(NULL);
    return;
  }
  int flags = fcntl(sock, F_GETFL, 0);
  fcntl(sock, F_SETFL, flags | O_NONBLOCK);
  struct sockaddr_in addr = {0};
  addr.sin_family = AF_INET;
  addr.sin_port = htons(AL_UDP_STREAM_PORT);
  addr.sin_addr.s_addr = htonl(INADDR_ANY);
  if (bind(sock, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
    ESP_LOGE(TAG, "bind %d failed", AL_UDP_STREAM_PORT);
    close(sock);
    vTaskDelete(NULL);
    return;
  }
  ESP_LOGI(TAG, "V2.1/legacy listen UDP %d", AL_UDP_STREAM_PORT);

  uint8_t buf[1500];
  while (1) {
    struct sockaddr_in src;
    socklen_t sl = sizeof(src);
    int n = recvfrom(sock, buf, sizeof(buf), 0, (struct sockaddr *)&src, &sl);
    if (n > 0) {
      if (al_usb_recent()) {
        continue;
      }
      dispatch(buf, n);
      /* Drain remaining datagrams so fragments are not lost. */
      while (1) {
        sl = sizeof(src);
        int m = recvfrom(sock, buf, sizeof(buf), 0, (struct sockaddr *)&src, &sl);
        if (m <= 0) {
          break;
        }
        if (!al_usb_recent()) {
          dispatch(buf, m);
        }
      }
    } else {
      vTaskDelay(pdMS_TO_TICKS(5));
    }
  }
}

void al_stream_udp_start(void) {
  al_stream_rx_init();
  xTaskCreate(stream_task, "al_stream", 6144, NULL, 6, NULL);
}
