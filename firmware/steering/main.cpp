// A bench build of the steering module. It works out what it would ask the valve for and says so in
// its log and readings. It drives nothing: no output pin is even set up.
#include <Arduino.h>

#include <esp_board.h>

#include "steering.h"

namespace {

constexpr Version kVersion{0, 1, 0};

EspBoard board(steering::definition);
Module steering_module(steering::definition, kVersion, board);
Steering role(steering_module, nullptr);

void report() {
  static uint32_t reported_at = 0;
  if (since(reported_at, millis()) < 1000) return;
  reported_at = millis();
  switch (role.trust()) {
    case RoadSpeed::Trust::Missing:
      log_line("bench: no road speed, would ask for nothing");
      break;
    case RoadSpeed::Trust::Implausible:
      log_line("bench: road speed cannot be right, would ask for nothing");
      break;
    case RoadSpeed::Trust::Good:
      log_line("bench: %.1f km/h, would ask for %.0f mA", role.kph().value_or(0), role.target());
      break;
  }
}

}  // namespace

constinit const esp_app_desc_t esp_app_desc = describe(steering::definition, kVersion);

void setup() {
  board.start(steering_module, role);
  log_line("bench build: nothing is driven");
}

void loop() {
  board.run(steering_module);
  report();
}
