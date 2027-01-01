// The button pad: sixteen lit buttons that each send K-CAN messages.
#include <Arduino.h>

#include <esp_board.h>

#include "generated/button-pad.h"

namespace {

constexpr Version kVersion{0, 1, 0};

class Pad : public Role {
 public:
  bool read(uint16_t id, Answer &out, uint32_t now) override {
    switch (id) {
      case button_pad::reading_uptime:
        out.add_u32(now / 1000);
        return true;
      case button_pad::reading_supply:
        out.add_u16(EspBoard::supply_millivolts() / 10);
        return true;
    }
    return false;
  }

  void tick(uint32_t) override {}
};

EspBoard board(button_pad::definition);
Module pad_module(button_pad::definition, kVersion, board);
Pad pad;

}  // namespace

void setup() { board.start(pad_module, pad); }

void loop() { board.run(pad_module); }
