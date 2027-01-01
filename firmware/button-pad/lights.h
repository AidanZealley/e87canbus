// What colour every button should be right now.
#pragma once

#include "key.h"

struct Colour {
  uint8_t red = 0, green = 0, blue = 0;
  bool operator==(const Colour &) const = default;
};
using Picture = std::array<Colour, kKeys>;

class Lights {
 public:
  static constexpr uint32_t kSentMs = 80;
  static constexpr uint32_t kRefusedMs = 600;
  static constexpr uint32_t kRefusedFlashMs = 100;
  static constexpr uint8_t kDim = 32;
  // A refused press still shows when the brightness is set lower than this.
  static constexpr uint8_t kLeastRefused = 16;

  // The button's message has gone out: it goes dark for a moment.
  void sent(uint8_t index, uint32_t now) { signals_[index] = {Signal::Sent, now}; }
  // The press did nothing, or not all of what it should: it flashes red.
  void refused(uint8_t index, uint32_t now) { signals_[index] = {Signal::Refused, now}; }

  void tick(uint32_t now) {
    for (Shown &shown : signals_) {
      const uint32_t lasts = shown.signal == Signal::Refused ? kRefusedMs : kSentMs;
      if (since(shown.at, now) >= lasts) shown.signal = Signal::None;
    }
  }

  // Nothing is brighter than `brightness`, which the definition file caps.
  Picture picture(const Keys &keys, uint8_t brightness, uint32_t now) const {
    Picture picture;
    for (size_t index = 0; index < kKeys; ++index) {
      const Shown &shown = signals_[index];
      switch (shown.signal) {
        case Signal::Sent:
          break;
        case Signal::Refused:
          if (since(shown.at, now) / kRefusedFlashMs % 2 == 0) {
            picture[index].red = std::max(brightness, kLeastRefused);
          }
          break;
        case Signal::None: {
          const Button &button = keys[index].button;
          if (!button.assigned()) break;
          const uint8_t level = keys[index].is_lit() ? styled(button.style, now) : kDim;
          picture[index] = {scaled(button.colour[0], level, brightness),
                            scaled(button.colour[1], level, brightness),
                            scaled(button.colour[2], level, brightness)};
          break;
        }
      }
    }
    return picture;
  }

 private:
  enum class Signal : uint8_t { None, Sent, Refused };
  struct Shown {
    Signal signal = Signal::None;
    uint32_t at = 0;
  };

  static uint8_t styled(Style style, uint32_t now) {
    switch (style) {
      case Style::Solid:
        break;
      case Style::Blink:
        return now / 500 % 2 == 0 ? 255 : kDim;
      case Style::Breathe: {
        const uint32_t phase = now % 2000;
        const uint32_t height = phase < 1000 ? phase : 2000 - phase;
        return kDim + height * (255 - kDim) / 1000;
      }
    }
    return 255;
  }

  // Rounds up, so a dim colour is not lost altogether.
  static uint8_t scaled(uint8_t channel, uint8_t level, uint8_t brightness) {
    constexpr uint32_t full = 255 * 255;
    return (uint32_t(channel) * level * brightness + full - 1) / full;
  }

  std::array<Shown, kKeys> signals_;
};
