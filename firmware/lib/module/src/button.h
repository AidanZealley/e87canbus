// One button's setting. The layout and its rules are defined in crates/core/src/action.rs.
#pragma once

#include <optional>

#include "bytes.h"
#include "can.h"

struct Rule {
  // 0 means no rule.
  uint16_t id = 0;
  uint8_t byte = 0;
  uint8_t mask = 0;
  uint8_t value = 0;
  bool differs = false;

  explicit operator bool() const { return id != 0; }
  bool operator==(const Rule &) const = default;
  // Nothing when the message is too short to hold the byte.
  std::optional<bool> matches(Bytes data) const {
    if (byte >= data.size()) return std::nullopt;
    return ((data[byte] & mask) == value) != differs;
  }
};

enum class Style : uint8_t { Solid, Blink, Breathe };
enum class Trigger : uint8_t { Press, WhileHeld };

struct Step {
  Frame frame;
  uint16_t wait_ms = 0;
};

struct Button {
  uint8_t colour[3] = {};
  Style style = Style::Solid;
  Trigger trigger = Trigger::Press;
  uint8_t repeat = 1;
  uint8_t step_count = 0;
  Rule blocked_when;
  Rule lit_when;
  Step steps[protocol::max_steps];

  // An unassigned button has no steps.
  bool assigned() const { return step_count > 0; }
};

inline std::optional<Rule> parse_rule(Bytes bytes) {
  Rule rule{read_u16(bytes, 0), bytes[2], bytes[3], bytes[4], bytes[5] == 1};
  if (!rule) return Rule{};
  if (rule.id > 0x7ff || rule.byte > 7 || bytes[5] > 1) return std::nullopt;
  return rule;
}

// Nothing unless every part of it is valid.
inline std::optional<Button> parse_button(Bytes bytes) {
  if (bytes.size() == 1 && bytes[0] == 0) return Button{};
  if (bytes.size() < protocol::button_header || bytes[0] != protocol::button_format) {
    return std::nullopt;
  }
  Button button;
  std::copy_n(&bytes[1], 3, button.colour);
  button.step_count = bytes[7];
  if (bytes[4] > uint8_t(Style::Breathe) || bytes[5] > uint8_t(Trigger::WhileHeld) ||
      bytes[6] == 0 || button.step_count == 0 || button.step_count > protocol::max_steps ||
      bytes.size() != protocol::button_header + button.step_count * protocol::button_step) {
    return std::nullopt;
  }
  button.style = Style(bytes[4]);
  button.trigger = Trigger(bytes[5]);
  button.repeat = bytes[6];

  const auto blocked = parse_rule(bytes.subspan(8, 6));
  const auto lit = parse_rule(bytes.subspan(14, 6));
  if (!blocked || !lit) return std::nullopt;
  button.blocked_when = *blocked;
  button.lit_when = *lit;

  uint32_t round_ms = 0;
  for (size_t index = 0; index < button.step_count; ++index) {
    const Bytes step =
        bytes.subspan(protocol::button_header + index * protocol::button_step, protocol::button_step);
    const uint16_t id = read_u16(step, 0);
    const uint8_t length = step[2];
    if (id > 0x7ff || length > 8) return std::nullopt;
    button.steps[index] = {Frame(id, step.subspan(3, length)), read_u16(step, 11)};
    round_ms += button.steps[index].wait_ms;
  }
  const bool repeats = button.repeat > 1 || button.trigger == Trigger::WhileHeld;
  if (repeats && round_ms < protocol::shortest_round_ms) return std::nullopt;
  return button;
}
