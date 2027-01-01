// Everything the shared library needs from hardware. board.cpp is the real one and the tests have
// a pretend one.
#pragma once

#include <span>

#include "can.h"

struct CanEvent {
  enum class Type : uint8_t {
    Heard,
    // What became of the frame given to `transmit`.
    Sent,
    NotSent,
    // The controller has left the bus after too many errors.
    BusOff,
    Rejoined,
  };
  Type type;
  // Only for `Heard`.
  Frame frame = {};
};

class Board {
 public:
  virtual ~Board() = default;

  // Opens the CAN controller, or reopens it, forgetting whatever it was doing. Must leave it
  // electrically silent for `Listen`.
  virtual void open_can(Access access) = 0;
  // One attempt, followed by exactly one `Sent` or `NotSent` unless the controller is reopened.
  virtual void transmit(const Frame &frame) = 0;
  virtual void rejoin_bus() = 0;
  virtual bool next(CanEvent &event) = 0;

  // Returns how much of the saved record was read, 0 when there is none.
  virtual size_t load(std::span<uint8_t> record) = 0;
  // All or nothing, even if power is lost part way.
  virtual bool save(Bytes record) = 0;

  virtual void usb_write(const char *text, size_t length) = 0;
  // Twelve hexadecimal characters that differ for every chip.
  virtual Bytes serial_number() = 0;
  virtual void restart() = 0;
};
