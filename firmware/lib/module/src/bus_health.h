// How the bus is doing, and when to rejoin it after bus-off.
#pragma once

#include <algorithm>

#include "can.h"

class BusHealth {
 public:
  // Doubles each time, so a shorted bus is disturbed less and less often.
  static constexpr uint32_t kFirstWaitMs = 250;
  static constexpr uint32_t kLongestWaitMs = 8000;
  // Frames in a row that nobody acknowledged before it counts as a fault.
  static constexpr uint8_t kFailuresForFault = 3;

  void sent(bool ok) {
    if (!ok) {
      failures_ = std::min<uint8_t>(failures_ + 1, kFailuresForFault);
      return;
    }
    failures_ = 0;
    wait_ms_ = kFirstWaitMs;
  }

  void bus_off(uint32_t now) {
    if (state_ == State::Off) return;
    state_ = State::Off;
    off_at_ = now;
  }

  // True once, when it is time to ask the controller to rejoin.
  bool should_rejoin(uint32_t now) {
    if (state_ != State::Off || since(off_at_, now) < wait_ms_) return false;
    state_ = State::Rejoining;
    wait_ms_ = std::min(wait_ms_ * 2, kLongestWaitMs);
    return true;
  }

  void rejoined() { state_ = State::On; }

  // The controller was opened again from scratch.
  void reset() { *this = {}; }

  bool on() const { return state_ == State::On; }
  bool fault() const { return state_ != State::On || failures_ >= kFailuresForFault; }

 private:
  enum class State : uint8_t { On, Off, Rejoining };

  State state_ = State::On;
  uint32_t off_at_ = 0;
  uint32_t wait_ms_ = kFirstWaitMs;
  uint8_t failures_ = 0;
};
