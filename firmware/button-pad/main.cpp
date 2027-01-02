// The button pad: sixteen lit buttons that each send K-CAN messages.
#include <Arduino.h>

#include <esp_board.h>

#include "trellis.h"

namespace {

constexpr Version kVersion{0, 1, 0};

EspBoard board(button_pad::definition);
Module pad_module(button_pad::definition, kVersion, board);
Trellis trellis;
Pad pad(pad_module, trellis, EspBoard::supply_millivolts);

}  // namespace

constinit const esp_app_desc_t esp_app_desc = describe(button_pad::definition, kVersion);

void setup() {
  board.start(pad_module, pad);
  trellis.start();
}

void loop() { board.run(pad_module); }
