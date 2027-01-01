#include "trellis.h"

#include <Adafruit_NeoTrellis.h>
#include <SPI.h>
#include <Wire.h>

namespace {

constexpr int kSda = 32;
constexpr int kScl = 33;
constexpr TickType_t kLookEvery = pdMS_TO_TICKS(20);
constexpr TickType_t kTryAgainAfter = pdMS_TO_TICKS(1000);

// The library's own NeoTrellis class does not say when a read has failed, and would then act on
// whatever was in memory. This uses the same base class and checks every transfer.
class Buttons : public seesaw_NeoPixel {
 public:
  Buttons() : seesaw_NeoPixel(kKeys, NEO_TRELLIS_NEOPIX_PIN, NEO_GRB + NEO_KHZ800, &Wire) {}

  // Resets the board, so it starts again with nothing held and every light off.
  bool start() {
    held_ = 0;
    shown_ = {};
    if (!begin(NEO_TRELLIS_ADDR)) return false;
    for (size_t key = 0; key < kKeys; ++key) {
      setKeypadEvent(NEO_TRELLIS_KEY(key), SEESAW_KEYPAD_EDGE_RISING, true);
      setKeypadEvent(NEO_TRELLIS_KEY(key), SEESAW_KEYPAD_EDGE_FALLING, true);
    }
    return true;
  }

  bool look(PanelReport &report) {
    uint8_t count = 0;
    if (!read(SEESAW_KEYPAD_BASE, SEESAW_KEYPAD_COUNT, &count, 1, 500)) return false;
    keyEventRaw events[16];
    count = std::min<uint8_t>(count, std::size(events));
    if (count > 0 && !readKeypad(events, count)) return false;
    report = {.found = true};
    for (size_t at = 0; at < count; ++at) {
      const uint8_t key = NEO_TRELLIS_SEESAW_KEY(events[at].bit.NUM);
      if (key >= kKeys) continue;
      const uint16_t bit = 1 << key;
      if (events[at].bit.EDGE == SEESAW_KEYPAD_EDGE_RISING) {
        held_ |= bit;
        report.pressed |= bit;
      } else if (events[at].bit.EDGE == SEESAW_KEYPAD_EDGE_FALLING) {
        held_ &= ~bit;
      }
    }
    report.held = held_;
    return true;
  }

  bool draw(const Picture &picture) {
    if (picture == shown_) return true;
    // The board takes at most 32 bytes at a time.
    constexpr size_t kAtOnce = 8;
    for (size_t first = 0; first < kKeys; first += kAtOnce) {
      uint8_t bytes[2 + kAtOnce * 3] = {0, uint8_t(first * 3)};
      for (size_t at = 0; at < kAtOnce; ++at) {
        const Colour &colour = picture[first + at];
        bytes[2 + at * 3] = colour.green;
        bytes[3 + at * 3] = colour.red;
        bytes[4 + at * 3] = colour.blue;
      }
      if (!write(SEESAW_NEOPIXEL_BASE, SEESAW_NEOPIXEL_BUF, bytes, sizeof(bytes))) return false;
    }
    if (!write(SEESAW_NEOPIXEL_BASE, SEESAW_NEOPIXEL_SHOW, nullptr, 0)) return false;
    shown_ = picture;
    return true;
  }

 private:
  uint16_t held_ = 0;
  Picture shown_;
};

}  // namespace

void Trellis::start() {
  reports_ = xQueueCreate(8, sizeof(PanelReport));
  pictures_ = xQueueCreate(1, sizeof(Picture));
  // The other processor, so the library's waiting never delays a K-CAN message.
  xTaskCreatePinnedToCore(task, "buttons", 6144, this, 1, nullptr, 1 - ARDUINO_RUNNING_CORE);
}

// The module looks every millisecond, so there is always room unless it has stopped.
bool Trellis::next(PanelReport &report) { return xQueueReceive(reports_, &report, 0) == pdTRUE; }

void Trellis::show(const Picture &picture) { xQueueOverwrite(pictures_, &picture); }

void Trellis::task(void *self) {
  const Trellis &trellis = *static_cast<Trellis *>(self);
  Wire.setPins(kSda, kScl);
  static Buttons buttons;
  bool found = false;
  Picture picture;
  for (;;) {
    if (!found) {
      found = buttons.start();
      if (found) log_line("buttons: found");
    }
    PanelReport report;
    if (found) {
      xQueueReceive(trellis.pictures_, &picture, 0);
      found = buttons.look(report) && buttons.draw(picture);
      if (!found) {
        log_line("buttons: stopped answering");
        report = {};
      }
    }
    xQueueSend(trellis.reports_, &report, 0);
    vTaskDelay(found ? kLookEvery : kTryAgainAfter);
  }
}
