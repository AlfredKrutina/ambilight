#pragma once

#include <stdbool.h>

void al_mqtt_start(void);
void al_mqtt_stop(void);
void al_mqtt_publish_home(void);
bool al_mqtt_connected(void);
