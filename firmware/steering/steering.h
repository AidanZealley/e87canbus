// Everything the steering module does, apart from driving a real valve.
#pragma once

#include "generated/steering.h"
#include "road_speed.h"
#include "valve.h"

class Steering : public Role {
 public:
  // Assistance arrives gradually and leaves at once.
  static constexpr float kRisePerMs = 0.5f;
  static constexpr uint8_t kChooseCurve = 1;

  // Without a valve it still works out what it would ask for, and drives nothing.
  Steering(Module &module, Valve *valve) : module_(module), valve_(valve) {}

  bool read(uint16_t id, Answer &out, uint32_t) override {
    switch (id) {
      case steering::reading_speed:
        out.add_u16(std::lround(speed_.kph().value_or(0) * 10));
        return true;
      case steering::reading_target:
        out.add_u16(std::lround(target_));
        return true;
      case steering::reading_measured:
        out.add_u16(std::lround(std::clamp(measured_, 0.0f, 65535.0f)));
        return true;
    }
    return false;
  }

  void settings_changed() override {
    const uint8_t active = module_.settings().get(steering::setting_active)[0];
    curve_.reset();
    if (active > 0) {
      curve_ = parse_curve(module_.settings().get(steering::setting_curve + active - 1));
    }
  }

  void heard(const Frame &frame, uint32_t now) override { speed_.heard(frame, now); }

  void command(Bytes bytes, uint32_t) override {
    if (bytes.size() != 2 || bytes[0] != kChooseCurve ||
        module_.set(steering::setting_active, bytes.subspan(1)) != Written::Ok) {
      log_line("a command it does not understand");
    }
  }

  void tick(uint32_t now) override {
    speed_.tick(now);
    // One step for each millisecond that has passed, so a pause does not change the timing.
    for (uint32_t count = std::min<uint32_t>(since(stepped_at_, now), 20); count > 0; --count) {
      step();
    }
    stepped_at_ = now;

    module_.fault(steering::fault_speed, speed_.trust() != RoadSpeed::Trust::Good);
    module_.fault(steering::fault_disconnected, check_.state() == ValveState::Disconnected);
    module_.fault(steering::fault_shorted, check_.state() == ValveState::Shorted);
    module_.fault(steering::fault_mismatch, check_.state() == ValveState::Mismatch);
  }

  float target() const { return target_; }
  RoadSpeed::Trust trust() const { return speed_.trust(); }
  std::optional<float> kph() const { return speed_.kph(); }

 private:
  // The only place that decides how much current there should be.
  float wanted() const {
    const auto kph = speed_.kph();
    if (!kph || !curve_ || check_.state() != ValveState::Working) return 0;
    return curve_->milliamps_at(*kph);
  }

  void step() {
    target_ = std::min(wanted(), target_ + kRisePerMs);
    if (!valve_) return;
    measured_ = valve_->milliamps();
    if (check_.check(target_, measured_, duty_) != ValveState::Working) target_ = 0;
    duty_ = control_.duty(target_, measured_);
    valve_->drive(duty_);
  }

  Module &module_;
  Valve *const valve_;

  RoadSpeed speed_;
  // Nothing when assistance is switched off.
  std::optional<Curve> curve_;
  CurrentControl control_;
  ValveCheck check_;
  float target_ = 0;
  float measured_ = 0;
  float duty_ = 0;
  uint32_t stepped_at_ = 0;
};
