// CAN frames, and what a module may put on the bus.
#pragma once

#include <algorithm>

#include "../../../generated/protocol.h"
#include "definition.h"

struct Frame {
  uint16_t id = 0;
  uint8_t length = 0;
  uint8_t data[8] = {};

  Frame() = default;
  Frame(uint16_t id, Bytes bytes) : id(id), length(std::min<size_t>(bytes.size(), 8)) {
    std::copy_n(bytes.begin(), length, data);
  }
  Bytes bytes() const { return {data, length}; }
};

enum class Access : uint8_t {
  // Electrically silent: the controller does not even acknowledge frames.
  Listen,
  // Acknowledges, and sends only the ids reserved for our own modules.
  Modules,
  // May also send messages the car's own units act on.
  Car,
};

inline constexpr uint16_t kFirstModuleId = protocol::announce_base;
inline constexpr uint16_t kLastModuleId = protocol::command_base + 0x0f;

// The only test of whether this module may send an id. Even at `car` it never pretends to be
// another module or the laptop.
constexpr bool permits(Access access, uint8_t node, uint16_t id) {
  if (access == Access::Listen || id > 0x7ff) return false;
  const bool reserved = id >= kFirstModuleId && id <= kLastModuleId;
  if (!reserved) return access == Access::Car;
  const bool command = id > protocol::command_base;
  return command || id == protocol::announce_base + node || id == protocol::response_base + node;
}

// Milliseconds since a moment, right across the clock's wrap after 49 days.
constexpr uint32_t since(uint32_t then, uint32_t now) { return now - then; }
