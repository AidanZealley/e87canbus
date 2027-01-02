// Sends what the buttons are set to send, one button at a time, so two sequences never mix.
#pragma once

#include "lights.h"

class Player {
 public:
  // A press that cannot start within this long is refused. Nothing should happen long after the
  // button was pressed.
  static constexpr uint32_t kPatienceMs = 1000;

  Player(Module &module, const Keys &keys, Lights &lights)
      : module_(module), keys_(keys), lights_(lights) {}

  void press(uint8_t index, uint32_t now) {
    if (!keys_[index].button.assigned()) return;
    join_queue({index, now, false});
  }
  // Every button that is down, one bit each.
  void hold(uint16_t held) { held_ = held; }

  void tick(uint32_t now) {
    give_up_on_late_presses(now);
    if (phase_ == Phase::Pausing && since(sent_at_, now) >= step().wait_ms) next_step(now);
    while (phase_ == Phase::Idle && waiting_count_ > 0) start(leave_queue(0), now);
  }

  // What became of the last frame.
  void sent(bool ok, uint32_t now) {
    if (phase_ != Phase::Sending) return;
    if (ok && !playing_.resumed && playing_.round == 0 && step_ == 0) {
      lights_.sent(playing_.index, now);
    }
    if (!ok) {
      log_line("button %u: 0x%03X was not sent", playing_.index + 1u, step().frame.id);
      // Nothing to undo when it is the first of a round.
      if (step_ == 0) return refuse(playing_.index, now);
      round_failed_ = true;
    }
    phase_ = Phase::Pausing;
    sent_at_ = now;
  }

  bool busy() const { return phase_ != Phase::Idle || waiting_count_ > 0; }

 private:
  enum class Phase : uint8_t { Idle, Sending, Pausing };
  struct Turn {
    uint8_t index = 0;
    uint32_t since = 0;
    // A held button that stood aside for another.
    bool resumed = false;
  };
  struct Playing {
    uint8_t index = 0;
    bool resumed = false;
    uint8_t round = 0;
    // A copy, so changing the setting cannot change a sequence part way through.
    Button button;
  };

  bool held(uint8_t index) const { return held_ >> index & 1; }
  const Step &step() const { return playing_.button.steps[step_]; }

  void start(const Turn &turn, uint32_t now) {
    playing_ = {turn.index, turn.resumed, 0, keys_[turn.index].button};
    // It may have been unassigned while it waited.
    if (playing_.button.assigned()) start_round(now);
  }

  void start_round(uint32_t now) {
    const Watch &blocked = keys_[playing_.index].blocked;
    if (blocked.has_rule() && blocked.matches() != false) {
      const bool known = blocked.matches().has_value();
      log_line("button %u: %s", playing_.index + 1u,
               known ? "blocked by the car's state" : "blocked, the car's state is not known");
      // Once it has done something, being blocked may just mean that it worked.
      if (known && (playing_.resumed || playing_.round > 0)) {
        phase_ = Phase::Idle;
      } else {
        refuse(playing_.index, now);
      }
      return;
    }
    step_ = 0;
    round_failed_ = false;
    send_step(now);
  }

  void send_step(uint32_t now) {
    phase_ = Phase::Sending;
    if (!module_.send(step().frame, now)) sent(false, now);
  }

  void next_step(uint32_t now) {
    if (++step_ < playing_.button.step_count) return send_step(now);
    if (round_failed_) return refuse(playing_.index, now);
    if (playing_.button.trigger == Trigger::Press) {
      if (++playing_.round < playing_.button.repeat) return start_round(now);
    } else if (held(playing_.index)) {
      if (waiting_count_ == 0) {
        playing_.resumed = true;
        return start_round(now);
      }
      join_queue({playing_.index, now, true});
    }
    phase_ = Phase::Idle;
  }

  void refuse(uint8_t index, uint32_t now) {
    phase_ = Phase::Idle;
    lights_.refused(index, now);
  }

  void give_up_on_late_presses(uint32_t now) {
    for (size_t at = 0; at < waiting_count_;) {
      const Turn &turn = waiting_[at];
      const bool still_wanted =
          keys_[turn.index].button.trigger == Trigger::WhileHeld && held(turn.index);
      if (still_wanted || since(turn.since, now) < kPatienceMs) {
        ++at;
        continue;
      }
      log_line("button %u: waited too long for another button", turn.index + 1u);
      lights_.refused(leave_queue(at).index, now);
    }
  }

  // Each button waits at most once, so there is always room.
  void join_queue(const Turn &turn) {
    for (size_t at = 0; at < waiting_count_; ++at) {
      if (waiting_[at].index == turn.index) return;
    }
    waiting_[waiting_count_++] = turn;
  }
  Turn leave_queue(size_t at) {
    const Turn turn = waiting_[at];
    std::copy(waiting_ + at + 1, waiting_ + waiting_count_, waiting_ + at);
    --waiting_count_;
    return turn;
  }

  Module &module_;
  const Keys &keys_;
  Lights &lights_;

  uint16_t held_ = 0;
  Turn waiting_[kKeys];
  size_t waiting_count_ = 0;

  // The rest means something only while the phase is not Idle.
  Phase phase_ = Phase::Idle;
  Playing playing_;
  uint8_t step_ = 0;
  // A step failed after an earlier one was sent. The round is still finished, so that lights are
  // not left on.
  bool round_failed_ = false;
  uint32_t sent_at_ = 0;
};
