// What a module's definition file becomes. The tables are generated into firmware/generated.
#pragma once

#include <cstddef>
#include <cstdint>
#include <span>

#include "../../../generated/protocol.h"

using Bytes = std::span<const uint8_t>;

enum class Kind : uint8_t { Toggle, Unsigned, Signed, Choice, Button, SteeringCurve };

struct Setting {
  uint16_t id;
  // More than one makes a series at consecutive ids.
  uint16_t count;
  Kind kind;
  // 0 when it varies, as a button's does.
  uint8_t length;
  Bytes fallback;
  int64_t min = 0;
  int64_t max = 0;
  Bytes options = {};
};

struct Definition {
  const char *key;
  uint8_t type;
  uint8_t node;
  // Faults the shared library raises itself.
  uint8_t can_fault;
  uint8_t settings_fault;
  std::span<const Setting> settings;
};

// Values of every setting, counting each one of a series.
inline constexpr size_t kMaxValues = 20;
// The longest one, a button with four steps.
inline constexpr size_t kMaxValueLength = 72;

constexpr bool fits(const Definition &definition) {
  size_t values = 0;
  for (const Setting &setting : definition.settings) {
    values += setting.count;
    if (setting.fallback.size() > kMaxValueLength) return false;
    if (setting.id < protocol::first_defined_id ||
        setting.id + setting.count - 1 > protocol::last_defined_id) {
      return false;
    }
  }
  return values <= kMaxValues;
}
