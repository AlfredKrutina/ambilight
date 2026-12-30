#include "mqtt_bridge.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "al_config.h"
#include "device_id.h"
#include "esp_log.h"
#include "esp_timer.h"
#include "light_model.h"
#include "mqtt_client.h"
#include "nvs_store.h"

static const char *TAG = "al_mqtt";
static esp_mqtt_client_handle_t s_cli;
static bool s_connected;
static char s_uri[96];
static char s_user[48];
static char s_pass[64];
static int64_t s_last_pub_us;
static al_home_state_t s_last_pub;
static bool s_ignore_echo;

static void topic(char *out, size_t n, const char *suffix) {
  snprintf(out, n, "alfred/devices/%s/%s", al_legacy_id(), suffix);
}

static void publish_status(const char *st) {
  if (!s_cli || !s_connected) {
    return;
  }
  char t[80];
  topic(t, sizeof(t), "status");
  char payload[40];
  snprintf(payload, sizeof(payload), "{\"status\":\"%s\"}", st);
  esp_mqtt_client_publish(s_cli, t, payload, 0, 1, 1);
}

void al_mqtt_publish_home(void) {
  if (!s_cli || !s_connected) {
    return;
  }
  al_home_state_t st;
  al_light_snapshot_home(&st);
  int64_t now = esp_timer_get_time();
  if (s_last_pub.power == st.power && s_last_pub.bri == st.bri &&
      s_last_pub.r == st.r && s_last_pub.g == st.g && s_last_pub.b == st.b &&
      (now - s_last_pub_us) < 400000) {
    return; /* ping-pong guard */
  }
  s_last_pub = st;
  s_last_pub_us = now;
  s_ignore_echo = true;

  char t[80];
  topic(t, sizeof(t), "power/state");
  esp_mqtt_client_publish(s_cli, t, st.power ? "true" : "false", 0, 1, 1);
  topic(t, sizeof(t), "brightness/state");
  char b[8];
  snprintf(b, sizeof(b), "%u", (unsigned)st.bri);
  esp_mqtt_client_publish(s_cli, t, b, 0, 1, 1);
  topic(t, sizeof(t), "color/state");
  char rgb[24];
  snprintf(rgb, sizeof(rgb), "%u,%u,%u", st.r, st.g, st.b);
  esp_mqtt_client_publish(s_cli, t, rgb, 0, 1, 1);
}

static void publish_ha_discovery(void) {
  char t[80];
  snprintf(t, sizeof(t), "homeassistant/light/%s/config", al_legacy_id());
  char payload[900];
  snprintf(payload, sizeof(payload),
           "{\"name\":\"AmbiLight %s\",\"unique_id\":\"%s_light\","
           "\"cmd_t\":\"alfred/devices/%s/power\","
           "\"stat_t\":\"alfred/devices/%s/power/state\","
           "\"pl_on\":\"true\",\"pl_off\":\"false\","
           "\"bri_cmd_t\":\"alfred/devices/%s/brightness\","
           "\"bri_stat_t\":\"alfred/devices/%s/brightness/state\",\"bri_scl\":"
           "100,"
           "\"rgb_cmd_t\":\"alfred/devices/%s/color\","
           "\"rgb_stat_t\":\"alfred/devices/%s/color/state\","
           "\"avty_t\":\"alfred/devices/%s/status\","
           "\"pl_avail\":\"{\\\"status\\\":\\\"online\\\"}\","
           "\"pl_not_avail\":\"{\\\"status\\\":\\\"offline\\\"}\","
           "\"dev\":{\"ids\":[\"%s\",\"%s\"],\"name\":\"AmbiLight "
           "V2\",\"mf\":\"Alfred\",\"mdl\":\"ESP32-C3\"}}",
           al_legacy_id(), al_device_id(), al_legacy_id(), al_legacy_id(),
           al_legacy_id(), al_legacy_id(), al_legacy_id(), al_legacy_id(),
           al_legacy_id(), al_legacy_id(), al_device_id());
  esp_mqtt_client_publish(s_cli, t, payload, 0, 1, 1);
}

static bool topic_ends(const char *topic, int topic_len, const char *suf) {
  size_t sl = strlen(suf);
  if ((int)sl > topic_len) {
    return false;
  }
  return strncmp(topic + topic_len - (int)sl, suf, sl) == 0;
}

static void on_mqtt(void *args, esp_event_base_t base, int32_t id, void *data) {
  (void)args;
  (void)base;
  (void)id;
  esp_mqtt_event_handle_t ev = data;
  if (ev->event_id == MQTT_EVENT_CONNECTED) {
    s_connected = true;
    ESP_LOGI(TAG, "MQTT connected, publishing ONLINE");
    char sub[80];
    snprintf(sub, sizeof(sub), "alfred/devices/%s/#", al_legacy_id());
    esp_mqtt_client_subscribe(s_cli, sub, 0);
    publish_ha_discovery();
    publish_status("online");
    al_mqtt_publish_home();
  } else if (ev->event_id == MQTT_EVENT_DISCONNECTED) {
    s_connected = false;
  } else if (ev->event_id == MQTT_EVENT_DATA) {
    char t[96];
    int tl = ev->topic_len < 95 ? ev->topic_len : 95;
    memcpy(t, ev->topic, tl);
    t[tl] = 0;
    char *payload = malloc(ev->data_len + 1);
    if (!payload) {
      return;
    }
    memcpy(payload, ev->data, ev->data_len);
    payload[ev->data_len] = 0;

    if (strstr(t, "/state")) {
      free(payload);
      return; /* ignore retained state echoes */
    }
    if (s_ignore_echo) {
      s_ignore_echo = false;
    }

    al_home_state_t st;
    al_light_snapshot_home(&st);
    bool changed = false;
    if (topic_ends(t, tl, "/power")) {
      st.power = (payload[0] == '1' || strstr(payload, "true")) ? 1 : 0;
      changed = true;
    } else if (topic_ends(t, tl, "/brightness")) {
      int v = atoi(payload);
      if (v < 0) {
        v = 0;
      }
      if (v > 100) {
        v = 100;
      }
      st.bri = (uint8_t)v;
      changed = true;
    } else if (topic_ends(t, tl, "/color")) {
      int r = 0, g = 0, b = 0;
      if (sscanf(payload, "%d,%d,%d", &r, &g, &b) == 3) {
        st.r = (uint8_t)r;
        st.g = (uint8_t)g;
        st.b = (uint8_t)b;
        changed = true;
      }
    }
    if (changed && !al_light_streaming() && !al_light_manual_override()) {
      al_light_apply_home(&st, true); /* persist last_home_state */
      al_mqtt_publish_home();
    }
    free(payload);
  }
}

void al_mqtt_start(void) {
  if (s_cli) {
    return;
  }
  if (!al_nvs_get_mqtt(s_uri, sizeof(s_uri), s_user, sizeof(s_user), s_pass,
                       sizeof(s_pass))) {
    ESP_LOGI(TAG, "no MQTT URI; HA bridge idle");
    return;
  }
  char lwt[80];
  topic(lwt, sizeof(lwt), "status");
  static char lwt_topic[80];
  strncpy(lwt_topic, lwt, sizeof(lwt_topic) - 1);

  esp_mqtt_client_config_t cfg = {
      .broker.address.uri = s_uri,
      .credentials.username = s_user[0] ? s_user : NULL,
      .credentials.authentication.password = s_pass[0] ? s_pass : NULL,
      .session.last_will.topic = lwt_topic,
      .session.last_will.msg = "{\"status\":\"offline\"}",
      .session.last_will.qos = 1,
      .session.last_will.retain = 1,
  };
  s_cli = esp_mqtt_client_init(&cfg);
  if (!s_cli) {
    return;
  }
  esp_mqtt_client_register_event(s_cli, ESP_EVENT_ANY_ID, on_mqtt, NULL);
  esp_mqtt_client_start(s_cli);
}

void al_mqtt_stop(void) {
  if (!s_cli) {
    return;
  }
  publish_status("offline");
  esp_mqtt_client_stop(s_cli);
  esp_mqtt_client_destroy(s_cli);
  s_cli = NULL;
  s_connected = false;
}

bool al_mqtt_connected(void) { return s_connected; }
