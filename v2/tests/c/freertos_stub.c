#include "freertos/semphr.h"

static int s_mutex;

SemaphoreHandle_t xSemaphoreCreateMutex(void) { return &s_mutex; }

BaseType_t xSemaphoreTake(SemaphoreHandle_t sem, TickType_t ticks) {
  (void)sem;
  (void)ticks;
  return pdTRUE;
}

BaseType_t xSemaphoreGive(SemaphoreHandle_t sem) {
  (void)sem;
  return pdTRUE;
}
