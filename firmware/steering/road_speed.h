// Road speed as the car reports it, and whether to believe it. Believing a speed that is too low
// would make the steering light at high speed, so that is the mistake this avoids.
#pragma once

#include <cmath>

#include <module.h>

class RoadSpeed {
 public:
  enum class Trust : uint8_t {
    // Nothing heard recently, or not enough yet.
    Missing,
    // Heard, but it cannot be right.
    Implausible,
    Good,
  };

  // Provisional until the message has been recorded on the car. See docs/steering.md.
  static constexpr uint32_t kStaleMs = 200;
  static constexpr uint8_t kEnough = 5;
  // Tyres manage about 40 km/h every second.
  static constexpr float kChangePerMs = 0.1f;
  static constexpr float kSlackKph = 1;

  void heard(const Frame &frame, uint32_t now) {
    if (frame.id != protocol::road_speed_id) return;
    const float allowed = kSlackKph + since(heard_at_, now) * kChangePerMs;
    heard_at_ = now;

    const uint16_t decikph = frame.data[0] | (frame.data[1] & 0x0f) << 8;
    if (frame.length < 2 || decikph > protocol::max_decikph) {
      trust_ = Trust::Implausible;
      in_a_row_ = 0;
      return;
    }
    const float kph = decikph / 10.0f;
    // The car may have slowed down during a silence.
    if (trust_ == Trust::Missing && in_a_row_ == 0) lowest_ -= allowed;
    const bool follows = in_a_row_ > 0 && std::abs(kph - latest_) <= allowed;
    in_a_row_ = follows ? std::min<uint8_t>(in_a_row_ + 1, kEnough) : 1;
    latest_ = kph;

    if (trust_ == Trust::Good && !follows) trust_ = Trust::Implausible;
    if (in_a_row_ < kEnough) return;
    // After an impossible drop, a steady low speed is not believed however long it lasts. Only
    // coming back to where the car could be, silence, or a restart clears that.
    trust_ = kph >= lowest_ ? Trust::Good : Trust::Implausible;
    if (trust_ == Trust::Good) lowest_ = kph - allowed;
  }

  void tick(uint32_t now) {
    if (since(heard_at_, now) < kStaleMs) return;
    trust_ = Trust::Missing;
    in_a_row_ = 0;
  }

  Trust trust() const { return trust_; }
  // Nothing unless it can be believed.
  std::optional<float> kph() const {
    if (trust_ != Trust::Good) return std::nullopt;
    return latest_;
  }

 private:
  Trust trust_ = Trust::Missing;
  float latest_ = 0;
  uint32_t heard_at_ = 0;
  // How many messages have followed on sensibly from each other.
  uint8_t in_a_row_ = 0;
  // The lowest speed the car could be doing, going by the last speed believed.
  float lowest_ = 0;
};
