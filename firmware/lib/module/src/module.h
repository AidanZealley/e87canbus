// What every module does: announce itself, answer requests over K-CAN and USB, keep its settings,
// and stay within its access level. What makes one module different from another is its `Role`.
#pragma once

#include <isotp.h>

#include <array>

#include "board.h"
#include "bus_health.h"
#include "log.h"
#include "outbox.h"
#include "settings.h"
#include "usb_line.h"

struct Version {
  uint8_t major, minor, patch;
};

// Such as `0.1.0`, ending in a zero. By hand because Arduino compiles as C++20, where the standard
// library can only do this at run time, and the built file needs it sooner.
constexpr std::array<char, sizeof "255.255.255"> text(Version version) {
  std::array<char, sizeof "255.255.255"> out = {};
  size_t at = 0;
  for (const uint8_t part : {version.major, version.minor, version.patch}) {
    if (at > 0) out[at++] = '.';
    if (part >= 100) out[at++] = char('0' + part / 100);
    if (part >= 10) out[at++] = char('0' + part / 10 % 10);
    out[at++] = char('0' + part % 10);
  }
  return out;
}

using Answer = Message<protocol::max_message>;

class Role {
 public:
  virtual ~Role() = default;
  // Adds the value of a reading to `out`. False when there is no such reading.
  virtual bool read(uint16_t id, Answer &out, uint32_t now) = 0;
  virtual void tick(uint32_t now) = 0;
  virtual void heard(const Frame &, uint32_t) {}
  // What became of a frame passed to `Module::send`.
  virtual void sent(bool, uint32_t) {}
  // A one-frame command from another module.
  virtual void command(Bytes, uint32_t) {}
  // Settings were read from flash, or any of them changed.
  virtual void settings_changed() {}
  // While true, anything that would interrupt is refused: saving, restarting, changing access.
  virtual bool busy() const { return false; }
};

class Module {
 public:
  Module(const Definition &definition, Version version, Board &board)
      : definition_(definition), version_(version), board_(board), settings_(definition) {}
  // isotp-c keeps pointers into this.
  Module(const Module &) = delete;

  void start(Role &role, uint32_t now);
  // Call about once a millisecond.
  void tick(uint32_t now);
  void usb_read(char character, uint32_t now);

  // Sends a frame on the role's behalf. False when it cannot be sent at all. Otherwise
  // `Role::sent` follows.
  bool send(const Frame &frame, uint32_t now);

  const Settings &settings() const { return settings_; }
  Written set(uint16_t id, Bytes value);
  void fault(uint8_t bit, bool present) { faults_ = present ? faults_ | bit : faults_ & ~bit; }

  // Used by isotp-c.
  bool transmit(const Frame &frame, Sender sender, uint32_t now);
  uint32_t now() const { return now_; }

 private:
  void hear(const Frame &frame);
  void answer(Bytes request, Answer &out);
  uint8_t read(uint16_t id, Answer &out);
  uint8_t write(uint16_t id, Bytes value);
  uint8_t run(uint16_t routine);
  void announcement(Answer &out) const;
  void announce();
  void attempted(bool sent);
  void report(const Outbox::Result &result);
  void settle();
  void open_can();

  const Definition &definition_;
  const Version version_;
  Board &board_;
  Role *role_ = nullptr;

  Settings settings_;
  Outbox outbox_;
  BusHealth health_;
  UsbReader usb_;
  IsoTpLink link_ = {};
  uint8_t link_sending_[protocol::max_message];
  uint8_t link_receiving_[protocol::max_message];

  // What the controller was last opened with. `settle` brings it into line with the setting.
  Access open_as_ = Access::Listen;
  bool restarting_ = false;
  uint8_t faults_ = 0;
  uint8_t counter_ = 0;
  uint32_t announced_at_ = 0;
  uint32_t now_ = 0;
};
