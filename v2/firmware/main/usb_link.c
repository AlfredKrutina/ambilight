#include "usb_link.h"

#include <stdio.h>
#include <string.h>

#include "al_config.h"
#include "cJSON.h"
#include "device_id.h"
#include "driver/usb_serial_jtag.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "light_model.h"
#include "nvs_store.h"
#include "stream_proto.h"
#include "stream_rx.h"
#include "wifi_mgr.h"

static const char *TAG = "al_usb";
static volatile int64_t s_last_stream_us;

bool al_usb_recent(void) {
  return s_last_stream_us &&
         (esp_timer_get_time() - s_last_stream_us) < (AL_USB_GATE_MS * 1000LL);
}

static void usb_write(const uint8_t *p, size_t n) {
  usb_serial_jtag_write_bytes(p, n, pdMS_TO_TICKS(20));
}

static void handle_json_line(char *line) {
  cJSON *root = cJSON_Parse(line);
  if (!root) {
    return;
  }
  const cJSON *op = cJSON_GetObjectItemCaseSensitive(root, "op");
  const cJSON *seqv = cJSON_GetObjectItemCaseSensitive(root, "seq");
  uint32_t seq = cJSON_IsNumber(seqv) ? (uint32_t)seqv->valueint : 0;
  if (cJSON_IsString(op)) {
    const char *o = op->valuestring;
    if (strcmp(o, "hello") == 0 || strcmp(o, "ping") == 0) {
      /* reply below */
    } else if (strcmp(o, "on") == 0) {
      al_light_set_power(true, seq);
    } else if (strcmp(o, "off") == 0) {
      al_light_set_power(false, seq);
    } else if (strcmp(o, "bri") == 0) {
      const cJSON *v = cJSON_GetObjectItemCaseSensitive(root, "v");
      al_light_set_brightness(cJSON_IsNumber(v) ? (uint8_t)v->valueint : 40, seq);
    } else if (strcmp(o, "color") == 0) {
      const cJSON *r = cJSON_GetObjectItemCaseSensitive(root, "r");
      const cJSON *g = cJSON_GetObjectItemCaseSensitive(root, "g");
      const cJSON *b = cJSON_GetObjectItemCaseSensitive(root, "b");
      al_light_set_color(cJSON_IsNumber(r) ? (uint8_t)r->valueint : 255,
                         cJSON_IsNumber(g) ? (uint8_t)g->valueint : 180,
                         cJSON_IsNumber(b) ? (uint8_t)b->valueint : 50, seq);
    } else if (strcmp(o, "leds") == 0) {
      const cJSON *v = cJSON_GetObjectItemCaseSensitive(root, "v");
      if (cJSON_IsNumber(v) && v->valueint >= 1 && v->valueint <= AL_LED_MAX) {
        al_light_set_led_count((uint16_t)v->valueint);
      }
    } else if (strcmp(o, "wifi") == 0) {
      const cJSON *ssid = cJSON_GetObjectItemCaseSensitive(root, "ssid");
      const cJSON *pass = cJSON_GetObjectItemCaseSensitive(root, "pass");
      if (cJSON_IsString(ssid)) {
        al_wifi_set_creds(ssid->valuestring,
                          cJSON_IsString(pass) ? pass->valuestring : "");
      }
    } else if (strcmp(o, "identify") == 0) {
      al_light_identify();
    } else if (strcmp(o, "override") == 0) {
      const cJSON *v = cJSON_GetObjectItemCaseSensitive(root, "v");
      al_light_set_manual_override(cJSON_IsNumber(v) && v->valueint != 0);
    } else if (strcmp(o, "calibrate") == 0) {
      const cJSON *v = cJSON_GetObjectItemCaseSensitive(root, "v");
      if (cJSON_IsNumber(v) && v->valueint >= 0 && v->valueint <= AL_LED_MAX) {
        al_light_calibrate((uint16_t)v->valueint);
      }
    }
  }
  char reply[192];
  int n = snprintf(reply, sizeof(reply),
                   "{\"op\":\"hello\",\"id\":\"%s\",\"legacy\":\"%s\",\"fw\":\"%"
                   "s\",\"leds\":%u,\"led_count\":%u}\n",
                   al_device_id(), al_legacy_id(), AL_FW_VERSION,
                   (unsigned)al_light_led_count(),
                   (unsigned)al_light_led_count());
  if (n > 0) {
    usb_write((const uint8_t *)reply, (size_t)n);
  }
  cJSON_Delete(root);
}

static void apply_usb_payload(const uint8_t *decoded, size_t n) {
  if (n >= 3 && decoded[0] == 'A' && decoded[1] == 'L' &&
      decoded[2] == AL_PROTO_VERSION) {
    s_last_stream_us = esp_timer_get_time();
    al_stream_rx_bytes(decoded, n, AL_RX_USB);
    return;
  }
  if (n >= 6 && decoded[0] == 'A' && decoded[1] == 'L') {
    uint16_t seq = (uint16_t)(((uint16_t)decoded[2] << 8) | decoded[3]);
    uint16_t count = (uint16_t)(((uint16_t)decoded[4] << 8) | decoded[5]);
    if (count >= 1 && count <= AL_LED_MAX && 6 + (size_t)count * 3 <= n) {
      s_last_stream_us = esp_timer_get_time();
      al_light_submit_stream(decoded + 6, count, 0, seq, 0);
    } else {
      al_light_note_drop(count < 1 || count > AL_LED_MAX ? "bad_led_count" : "bad_len");
    }
  }
}

static void usb_task(void *arg) {
  (void)arg;
  usb_serial_jtag_driver_config_t cfg = {
      .rx_buffer_size = 4096,
      .tx_buffer_size = 1024,
  };
  ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&cfg));
  ESP_LOGI(TAG, "USB-Serial-JTAG ready id=%s", al_device_id());
  al_stream_rx_init();

  static uint8_t buf[1024];
  static char line[512];
  static uint8_t cobs[4096];
  static uint8_t decoded[4096];
  int line_len = 0;
  size_t cobs_len = 0;
  enum { ST_IDLE, ST_JSON, ST_COBS } st = ST_IDLE;

  while (1) {
    int n = usb_serial_jtag_read_bytes(buf, sizeof(buf), pdMS_TO_TICKS(10));
    if (n <= 0) {
      continue;
    }
    for (int i = 0; i < n; i++) {
      uint8_t b = buf[i];
      if (st == ST_IDLE) {
        if (b == 0xAA) {
          uint8_t pong = 0xBB;
          usb_write(&pong, 1);
          char hello[96];
          int hn = snprintf(hello, sizeof(hello), "ALV2 %s\n", al_device_id());
          if (hn > 0) {
            usb_write((const uint8_t *)hello, (size_t)hn);
          }
          continue;
        }
        if (b == '{') {
          st = ST_JSON;
          line[0] = '{';
          line_len = 1;
          cobs[0] = b;
          cobs_len = 1;
          continue;
        }
        if (b != 0x00) {
          st = ST_COBS;
          cobs[0] = b;
          cobs_len = 1;
        }
        continue;
      }
      if (st == ST_JSON) {
        if (b == 0x00) {
          /* COBS frames can start with '{'; a 0x00 terminator means binary. */
          size_t dn = al_cobs_decode(cobs, cobs_len, decoded, sizeof(decoded));
          if (dn > 0) {
            apply_usb_payload(decoded, dn);
          } else {
            al_light_note_drop("bad_len");
          }
          cobs_len = 0;
          line_len = 0;
          st = ST_IDLE;
          continue;
        }
        if (line_len < (int)sizeof(line) - 1) {
          line[line_len++] = (char)b;
        }
        if (cobs_len < sizeof(cobs)) {
          cobs[cobs_len++] = b;
        }
        if (b == '\n') {
          line[line_len] = '\0';
          handle_json_line(line);
          line_len = 0;
          cobs_len = 0;
          st = ST_IDLE;
        }
        continue;
      }
      if (st == ST_COBS) {
        if (b == 0x00) {
          size_t dn = al_cobs_decode(cobs, cobs_len, decoded, sizeof(decoded));
          if (dn > 0) {
            apply_usb_payload(decoded, dn);
          } else {
            al_light_note_drop("bad_len");
          }
          cobs_len = 0;
          st = ST_IDLE;
        } else if (cobs_len < sizeof(cobs)) {
          cobs[cobs_len++] = b;
        } else {
          cobs_len = 0;
          st = ST_IDLE;
          al_light_note_drop("bad_len");
        }
      }
    }
  }
}

void al_usb_start(void) {
  xTaskCreate(usb_task, "al_usb", 8192, NULL, 7, NULL);
}
