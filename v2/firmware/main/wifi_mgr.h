#pragma once

#include <stdbool.h>
#include <stdint.h>

void al_wifi_start(void);
bool al_wifi_got_ip(void);
int al_wifi_rssi(void);
void al_wifi_ip_str(char *out, int out_len);
void al_wifi_set_creds(const char *ssid, const char *pass);
