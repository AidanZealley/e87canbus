// Holding the Servotronic valve at a current, and noticing when it is not behaving. The numbers are
// provisional until the real valve and driver have been measured. See docs/steering.md.
#pragma once

#include <cmath>

#include <module.h>

// The driver and the valve. There is no real one yet.
class Valve {
 public:
  virtual ~Valve() = default;
  virtual float milliamps() = 0;
  // How much of the time to connect the valve to the supply, 0 to 1. At 0 there is no assistance.
  virtual void drive(float duty) = 0;
};

// A proportional and integral controller, called once a millisecond.
class CurrentControl {
 public:
  static constexpr float kProportional = 0.0001f;
  static constexpr float kIntegralPerMs = 0.000015f;

  float duty(float target, float measured) {
    // Off at once, rather than after the integral has wound down. Also off when either is not a
    // number.
    if (!(target > 0) || !std::isfinite(measured)) {
      integral_ = 0;
      return 0;
    }
    const float error = target - measured;
    // Kept within what the output can do, so it never has a surplus to unwind.
    integral_ = std::clamp(integral_ + error * kIntegralPerMs, 0.0f, 1.0f);
    return std::clamp(integral_ + error * kProportional, 0.0f, 1.0f);
  }

 private:
  float integral_ = 0;
};

enum class ValveState : uint8_t { Working, Disconnected, Shorted, Mismatch };

// Once it has found something wrong it stays found until the module restarts: an intermittent
// connection should not make the steering change again and again.
class ValveCheck {
 public:
  static constexpr float kNothing = 20;
  // Above the highest current a curve can ask for.
  static constexpr float kTooMuch = protocol::max_milliamps * 1.25f;
  static constexpr float kEnoughDuty = 0.3f;
  static constexpr float kClose = 80;
  static constexpr uint16_t kShortedMs = 5;
  static constexpr uint16_t kDisconnectedMs = 100;
  static constexpr uint16_t kMismatchMs = 500;

  // Call once a millisecond with the duty that gave this measurement.
  ValveState check(float target, float measured, float duty) {
    if (state_ != ValveState::Working) return state_;
    // Written so that a measurement that is not a number counts as wrong.
    if (lasted(shorted_ms_, !(measured <= kTooMuch), kShortedMs)) {
      state_ = ValveState::Shorted;
    } else if (lasted(disconnected_ms_, duty >= kEnoughDuty && measured < kNothing,
                      kDisconnectedMs)) {
      state_ = ValveState::Disconnected;
    } else if (lasted(mismatch_ms_, !(std::abs(measured - target) <= kClose), kMismatchMs)) {
      state_ = ValveState::Mismatch;
    }
    return state_;
  }

  ValveState state() const { return state_; }

 private:
  static bool lasted(uint16_t &milliseconds, bool wrong, uint16_t limit) {
    milliseconds = wrong ? milliseconds + 1 : 0;
    return milliseconds >= limit;
  }

  ValveState state_ = ValveState::Working;
  uint16_t shorted_ms_ = 0;
  uint16_t disconnected_ms_ = 0;
  uint16_t mismatch_ms_ = 0;
};
