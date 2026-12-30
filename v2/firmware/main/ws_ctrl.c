#include "ws_ctrl.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "al_config.h"
#include "cJSON.h"
#include "device_id.h"
#include "esp_heap_caps.h"
#include "esp_http_server.h"
#include "esp_log.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "light_model.h"
#include "mqtt_bridge.h"
#include "nvs_store.h"
#include "wifi_mgr.h"

static const char *TAG = "al_ws";
static httpd_handle_t s_httpd;
static int s_reset_reason;

static int json_int(const cJSON *o, const char *k, int def) {
  const cJSON *v = cJSON_GetObjectItemCaseSensitive(o, k);
  return cJSON_IsNumber(v) ? v->valueint : def;
}

static const char *json_str(const cJSON *o, const char *k) {
  const cJSON *v = cJSON_GetObjectItemCaseSensitive(o, k);
  return cJSON_IsString(v) ? v->valuestring : NULL;
}

static void fill_telemetry(cJSON *o) {
  uint8_t r, g, b;
  al_light_color(&r, &g, &b);
  char ip[16];
  al_wifi_ip_str(ip, sizeof(ip));
  cJSON_AddStringToObject(o, "id", al_device_id());
  cJSON_AddStringToObject(o, "legacy_id", al_legacy_id());
  cJSON_AddStringToObject(o, "fw", AL_FW_VERSION);
  cJSON_AddBoolToObject(o, "power", al_light_power());
  cJSON_AddNumberToObject(o, "bri", al_light_brightness());
  cJSON_AddNumberToObject(o, "r", r);
  cJSON_AddNumberToObject(o, "g", g);
  cJSON_AddNumberToObject(o, "b", b);
  cJSON_AddNumberToObject(o, "mode", (int)al_light_mode());
  cJSON_AddNumberToObject(o, "rssi", al_wifi_rssi());
  cJSON_AddNumberToObject(o, "uptime_s",
                          (double)(esp_timer_get_time() / 1000000LL));
  cJSON_AddNumberToObject(o, "reset_reason", s_reset_reason);
  cJSON_AddNumberToObject(o, "led_count", al_light_led_count());
  cJSON_AddNumberToObject(
      o, "free_heap", (double)heap_caps_get_free_size(MALLOC_CAP_INTERNAL));
  cJSON_AddStringToObject(o, "ip", ip);
  cJSON_AddBoolToObject(o, "mqtt", al_mqtt_connected());
  al_light_stats_t st;
  al_light_stats(&st);
  cJSON_AddNumberToObject(o, "rx_fps", st.rx_fps);
  cJSON_AddNumberToObject(o, "accepted_frames", st.accepted_frames);
  cJSON_AddNumberToObject(o, "dropped_seq", st.dropped_seq);
  cJSON_AddNumberToObject(o, "crc_err", st.crc_err);
  cJSON_AddStringToObject(o, "last_drop_reason",
                          st.last_drop_reason ? st.last_drop_reason : "none");
  cJSON_AddStringToObject(o, "active_owner",
                          st.active_owner ? st.active_owner : "home");
  cJSON *led0 = cJSON_AddArrayToObject(o, "last_led0_rgb");
  if (led0) {
    cJSON_AddItemToArray(led0, cJSON_CreateNumber(st.last_led0_r));
    cJSON_AddItemToArray(led0, cJSON_CreateNumber(st.last_led0_g));
    cJSON_AddItemToArray(led0, cJSON_CreateNumber(st.last_led0_b));
  }
  cJSON_AddNumberToObject(o, "late_frames", st.late_frames);
  cJSON_AddNumberToObject(o, "max_gap_ms", st.max_gap_ms);
  cJSON_AddStringToObject(o, "led_backend", al_light_backend());
}

static esp_err_t send_json(httpd_req_t *req, cJSON *o) {
  char *txt = cJSON_PrintUnformatted(o);
  if (!txt) {
    return ESP_FAIL;
  }
  httpd_ws_frame_t frame = {
      .type = HTTPD_WS_TYPE_TEXT,
      .payload = (uint8_t *)txt,
      .len = strlen(txt),
  };
  esp_err_t err = httpd_ws_send_frame(req, &frame);
  free(txt);
  return err;
}

static void handle_cmd(httpd_req_t *req, const char *payload) {
  cJSON *root = cJSON_Parse(payload);
  if (!root) {
    return;
  }
  const char *op = json_str(root, "op");
  uint32_t seq = (uint32_t)json_int(root, "seq", 0);
  if (!op) {
    cJSON_Delete(root);
    return;
  }
  if (strcmp(op, "on") == 0) {
    al_light_set_power(true, seq);
  } else if (strcmp(op, "off") == 0) {
    al_light_set_power(false, seq);
  } else if (strcmp(op, "bri") == 0) {
    al_light_set_brightness((uint8_t)json_int(root, "v", 40), seq);
  } else if (strcmp(op, "color") == 0) {
    al_light_set_color((uint8_t)json_int(root, "r", 255),
                       (uint8_t)json_int(root, "g", 180),
                       (uint8_t)json_int(root, "b", 50), seq);
  } else if (strcmp(op, "mode") == 0) {
    const char *m = json_str(root, "v");
    al_mode_t mode = AL_MODE_HOME;
    if (m && strcmp(m, "off") == 0) {
      mode = AL_MODE_OFF;
    } else if (m && strcmp(m, "stream") == 0) {
      mode = AL_MODE_STREAM;
    }
    al_light_set_mode(mode, seq);
  } else if (strcmp(op, "leds") == 0) {
    int n = json_int(root, "v", 0);
    if (n >= 1 && n <= AL_LED_MAX) {
      al_light_set_led_count((uint16_t)n);
    }
  } else if (strcmp(op, "identify") == 0) {
    al_light_identify();
  } else if (strcmp(op, "calibrate") == 0) {
    int n = json_int(root, "v", 0);
    if (n >= 0 && n <= AL_LED_MAX) {
      al_light_calibrate((uint16_t)n);
    }
  } else if (strcmp(op, "wifi") == 0) {
    const char *ssid = json_str(root, "ssid");
    const char *pass = json_str(root, "pass");
    if (ssid) {
      al_wifi_set_creds(ssid, pass ? pass : "");
    }
  } else if (strcmp(op, "mqtt") == 0) {
    al_nvs_set_mqtt(json_str(root, "uri"), json_str(root, "user"),
                    json_str(root, "pass"));
    al_mqtt_stop();
    al_mqtt_start();
  } else if (strcmp(op, "override") == 0) {
    al_light_set_manual_override(json_int(root, "v", 0) != 0);
  }

  cJSON *ack = cJSON_CreateObject();
  cJSON_AddStringToObject(ack, "op", "telemetry");
  cJSON_AddNumberToObject(ack, "seq", seq);
  fill_telemetry(ack);
  send_json(req, ack);
  cJSON_Delete(ack);
  cJSON_Delete(root);
}

static esp_err_t ws_handler(httpd_req_t *req) {
  if (req->method == HTTP_GET) {
    ESP_LOGI(TAG, "WS handshake");
    return ESP_OK;
  }
  httpd_ws_frame_t frame = {0};
  frame.type = HTTPD_WS_TYPE_TEXT;
  esp_err_t err = httpd_ws_recv_frame(req, &frame, 0);
  if (err != ESP_OK) {
    return err;
  }
  if (frame.len == 0 || frame.len > 1024) {
    return ESP_OK;
  }
  uint8_t *buf = calloc(1, frame.len + 1);
  if (!buf) {
    return ESP_ERR_NO_MEM;
  }
  frame.payload = buf;
  err = httpd_ws_recv_frame(req, &frame, frame.len);
  if (err == ESP_OK) {
    if (frame.type == HTTPD_WS_TYPE_TEXT) {
      handle_cmd(req, (char *)buf);
    } else if (frame.type == HTTPD_WS_TYPE_PING) {
      cJSON *ack = cJSON_CreateObject();
      cJSON_AddStringToObject(ack, "op", "telemetry");
      fill_telemetry(ack);
      send_json(req, ack);
      cJSON_Delete(ack);
    }
  }
  free(buf);
  return err;
}

static esp_err_t cmd_handler(httpd_req_t *req) {
  if (req->content_len <= 0 || req->content_len > 512) {
    httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "bad cmd");
    return ESP_FAIL;
  }
  char buf[513];
  int got = httpd_req_recv(req, buf, req->content_len);
  if (got <= 0) {
    return ESP_FAIL;
  }
  buf[got] = '\0';
  cJSON *root = cJSON_Parse(buf);
  if (!root) {
    httpd_resp_send_err(req, HTTPD_400_BAD_REQUEST, "json");
    return ESP_FAIL;
  }
  const char *op = json_str(root, "op");
  if (op && strcmp(op, "leds") == 0) {
    int n = json_int(root, "v", 0);
    if (n >= 1 && n <= AL_LED_MAX) {
      al_light_set_led_count((uint16_t)n);
    }
  } else if (op && strcmp(op, "identify") == 0) {
    al_light_identify();
  } else if (op && strcmp(op, "calibrate") == 0) {
    int n = json_int(root, "v", 0);
    if (n >= 0 && n <= AL_LED_MAX) {
      al_light_calibrate((uint16_t)n);
    }
  } else if (op && strcmp(op, "override") == 0) {
    al_light_set_manual_override(json_int(root, "v", 0) != 0);
  }
  cJSON_Delete(root);
  cJSON *ack = cJSON_CreateObject();
  fill_telemetry(ack);
  char *txt = cJSON_PrintUnformatted(ack);
  httpd_resp_set_type(req, "application/json");
  httpd_resp_send(req, txt ? txt : "{}", HTTPD_RESP_USE_STRLEN);
  free(txt);
  cJSON_Delete(ack);
  return ESP_OK;
}

static esp_err_t status_handler(httpd_req_t *req) {
  cJSON *o = cJSON_CreateObject();
  fill_telemetry(o);
  char *txt = cJSON_PrintUnformatted(o);
  httpd_resp_set_type(req, "application/json");
  httpd_resp_set_hdr(req, "Cache-Control", "no-store");
  httpd_resp_send(req, txt ? txt : "{}", HTTPD_RESP_USE_STRLEN);
  free(txt);
  cJSON_Delete(o);
  return ESP_OK;
}

void al_ws_start(void) {
  if (s_httpd) {
    return;
  }
  s_reset_reason = (int)esp_reset_reason();
  httpd_config_t cfg = HTTPD_DEFAULT_CONFIG();
  cfg.max_uri_handlers = 10;
  cfg.lru_purge_enable = true;
  cfg.recv_wait_timeout = 2;
  cfg.send_wait_timeout = 2;
  if (httpd_start(&s_httpd, &cfg) != ESP_OK) {
    ESP_LOGE(TAG, "httpd_start failed");
    s_httpd = NULL;
    return;
  }
  httpd_uri_t ws = {
      .uri = AL_WS_PATH,
      .method = HTTP_GET,
      .handler = ws_handler,
      .is_websocket = true,
  };
  httpd_register_uri_handler(s_httpd, &ws);
  httpd_uri_t st = {
      .uri = "/api/status",
      .method = HTTP_GET,
      .handler = status_handler,
  };
  httpd_register_uri_handler(s_httpd, &st);
  httpd_uri_t cmd = {
      .uri = "/api/cmd",
      .method = HTTP_POST,
      .handler = cmd_handler,
  };
  httpd_register_uri_handler(s_httpd, &cmd);
  ESP_LOGI(TAG, "HTTP /api/status + /api/cmd + WS %s", AL_WS_PATH);
}

void al_ws_stop(void) {
  if (s_httpd) {
    httpd_stop(s_httpd);
    s_httpd = NULL;
  }
}
