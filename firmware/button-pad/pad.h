// Everything the button pad does, apart from talking to the button board.
#pragma once

#include "generated/button-pad.h"
#include "player.h"

// One look at the button board.
struct PanelReport {
  // False when it did not answer.
  bool found = false;
  uint16_t held = 0;
  // Gone down since the last report, even if already up again.
  uint16_t pressed = 0;
};

// The button board. It is on a slow bus, so neither of these may wait for it.
class Panel {
 public:
  virtual ~Panel() = default;
  virtual bool next(PanelReport &report) = 0;
  virtual void show(const Picture &picture) = 0;
};

class Pad : public Role {
 public:
  // Buttons count as released when the board has been quiet for this long.
  static constexpr uint32_t kReleaseMs = 250;
  // Longer than the board takes to start.
  static constexpr uint32_t kLostMs = 3000;
  static constexpr uint32_t kBounceMs = 40;
  static constexpr uint32_t kPictureMs = 20;

  Pad(Module &module, Panel &panel, uint32_t (*supply_millivolts)())
      : module_(module),
        panel_(panel),
        supply_millivolts_(supply_millivolts),
        player_(module, keys_, lights_) {}

  bool read(uint16_t id, Answer &out, uint32_t now) override {
    switch (id) {
      case button_pad::reading_uptime:
        out.add_u32(now / 1000);
        return true;
      case button_pad::reading_supply:
        out.add_u16(supply_millivolts_() / 10);
        return true;
    }
    return false;
  }

  void settings_changed() override {
    for (size_t index = 0; index < kKeys; ++index) {
      const Bytes setting = module_.settings().get(button_pad::setting_button + index);
      keys_[index].assign(parse_button(setting).value_or(Button{}));
    }
  }

  void heard(const Frame &frame, uint32_t now) override {
    for (Key &key : keys_) key.heard(frame, now);
  }

  void tick(uint32_t now) override {
    for (Key &key : keys_) key.tick(now);

    PanelReport report;
    while (panel_.next(report)) {
      if (report.found) {
        found_at_ = now;
      } else {
        report = {};
      }
      hands(report, now);
    }
    if (since(found_at_, now) >= kReleaseMs) hands({}, now);
    module_.fault(button_pad::fault_panel, since(found_at_, now) >= kLostMs);

    player_.tick(now);

    lights_.tick(now);
    if (since(pictured_at_, now) >= kPictureMs) {
      pictured_at_ = now;
      panel_.show(lights_.picture(keys_, module_.settings().get(button_pad::setting_brightness)[0],
                                  now));
    }
  }

  void sent(bool ok, uint32_t now) override { player_.sent(ok, now); }
  bool busy() const override { return player_.busy(); }

 private:
  void hands(const PanelReport &report, uint32_t now) {
    player_.hold(report.held);
    for (size_t index = 0; index < kKeys; ++index) {
      const uint16_t bit = 1 << index;
      // A contact that bounces as it opens is not another press.
      if (report.pressed & bit && since(up_at_[index], now) >= kBounceMs) {
        player_.press(index, now);
      }
      if ((held_ | report.pressed) & ~report.held & bit) up_at_[index] = now;
    }
    held_ = report.held;
  }

  Module &module_;
  Panel &panel_;
  uint32_t (*supply_millivolts_)();

  Keys keys_;
  Lights lights_;
  Player player_;

  uint16_t held_ = 0;
  std::array<uint32_t, kKeys> up_at_ = {};
  uint32_t found_at_ = 0;
  uint32_t pictured_at_ = 0;
};
