// The Adafruit NeoTrellis, looked after by a task of its own. Its bus is slow and its library
// waits, so nothing else touches either.
#pragma once

#include <freertos/FreeRTOS.h>
#include <freertos/queue.h>

#include "pad.h"

class Trellis : public Panel {
 public:
  void start();
  bool next(PanelReport &report) override;
  void show(const Picture &picture) override;

 private:
  static void task(void *self);

  QueueHandle_t reports_ = nullptr;
  // Holds only the newest picture.
  QueueHandle_t pictures_ = nullptr;
};
