// What the pad knows about one of its buttons: its setting, and what the car last said about its
// rules.
#pragma once

#include <array>

#include <module.h>

class Watch {
 public:
  // Keeps what it knows when the rule has not changed.
  void follow(const Rule &rule) {
    if (rule == rule_) return;
    rule_ = rule;
    matches_.reset();
  }
  void heard(const Frame &frame, uint32_t now) {
    if (!rule_ || frame.id != rule_.id) return;
    matches_ = rule_.matches(frame.bytes());
    heard_at_ = now;
  }
  void tick(uint32_t now) {
    if (since(heard_at_, now) >= protocol::rule_fresh_ms) matches_.reset();
  }

  bool has_rule() const { return bool(rule_); }
  // Nothing when the message has not been seen recently, or was too short to tell.
  std::optional<bool> matches() const { return matches_; }

 private:
  Rule rule_;
  std::optional<bool> matches_;
  uint32_t heard_at_ = 0;
};

struct Key {
  Button button;
  Watch blocked;
  Watch lit;

  void assign(const Button &wanted) {
    button = wanted;
    blocked.follow(wanted.blocked_when);
    lit.follow(wanted.lit_when);
  }
  void heard(const Frame &frame, uint32_t now) {
    blocked.heard(frame, now);
    lit.heard(frame, now);
  }
  void tick(uint32_t now) {
    blocked.tick(now);
    lit.tick(now);
  }
  bool is_lit() const { return !lit.has_rule() || lit.matches().value_or(false); }
};

inline constexpr size_t kKeys = 16;
using Keys = std::array<Key, kKeys>;
