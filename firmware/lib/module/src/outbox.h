// Frames waiting to be sent. Hands the controller one at a time and tries each until its deadline,
// so a bus with nobody to answer is never flooded and nothing is ever sent late.
#pragma once

#include <optional>

#include "can.h"

// Who wants to know how a frame got on.
enum class Sender : uint8_t { Protocol, Role };

class Outbox {
 public:
  static constexpr uint32_t kDeadlineMs = 50;
  // Between attempts at one frame, about twice as long as a frame takes at 100 kbit/s.
  static constexpr uint32_t kRetryMs = 3;

  struct Result {
    Sender sender;
    bool sent;
  };

  // False when there is no room.
  bool push(const Frame &frame, Sender sender, uint32_t now) {
    if (count_ == kCapacity) return false;
    queue_[(first_ + count_++) % kCapacity] = {frame, sender, now};
    return true;
  }

  // The frame to give the controller now, if any. Each one returned must be followed by a call to
  // `attempted`.
  const Frame *next(uint32_t now) {
    if (count_ == 0 || state_ == State::WithController) return nullptr;
    if (state_ == State::Retrying && since(tried_at_, now) < kRetryMs) return nullptr;
    state_ = State::WithController;
    return &queue_[first_].frame;
  }

  // What the controller made of it. Returns a result once the frame is finished with.
  std::optional<Result> attempted(bool sent, uint32_t now) {
    if (state_ != State::WithController) return std::nullopt;
    const Entry &entry = queue_[first_];
    if (!sent && since(entry.pushed_at, now) < kDeadlineMs) {
      state_ = State::Retrying;
      tried_at_ = now;
      return std::nullopt;
    }
    return finish(sent);
  }

  // Gives up on the first frame if it has waited behind others for too long. Call until empty.
  std::optional<Result> expire(uint32_t now) {
    if (count_ == 0 || state_ == State::WithController ||
        since(queue_[first_].pushed_at, now) < kDeadlineMs) {
      return std::nullopt;
    }
    return finish(false);
  }

  bool empty() const { return count_ == 0; }

 private:
  static constexpr size_t kCapacity = 16;
  enum class State : uint8_t { Ready, WithController, Retrying };
  struct Entry {
    Frame frame;
    Sender sender;
    uint32_t pushed_at;
  };

  Result finish(bool sent) {
    const Result result{queue_[first_].sender, sent};
    first_ = (first_ + 1) % kCapacity;
    --count_;
    state_ = State::Ready;
    return result;
  }

  Entry queue_[kCapacity];
  size_t first_ = 0;
  size_t count_ = 0;
  State state_ = State::Ready;
  uint32_t tried_at_ = 0;
};
