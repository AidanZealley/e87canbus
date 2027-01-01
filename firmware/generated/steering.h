// Generated. See crates/core/tests/firmware_headers.rs.
#pragma once

#include <definition.h>

namespace steering {
inline constexpr uint16_t setting_active = 0x0100;
inline constexpr uint16_t setting_curve = 0x0110;
inline constexpr uint16_t reading_speed = 0x0300;
inline constexpr uint16_t reading_target = 0x0301;
inline constexpr uint16_t reading_measured = 0x0302;
inline constexpr uint16_t fault_speed = 0x0001;
inline constexpr uint16_t fault_disconnected = 0x0002;
inline constexpr uint16_t fault_shorted = 0x0004;
inline constexpr uint16_t fault_mismatch = 0x0008;
inline constexpr uint16_t fault_can = 0x0010;
inline constexpr uint16_t fault_settings = 0x0020;
inline constexpr uint8_t default_active[] = {0};
inline constexpr uint8_t options_active[] = {0, 1, 2, 3};
inline constexpr uint8_t default_curve[] = {0, 0, 3, 31, 0, 50, 3, 17, 0, 150, 2, 71, 1, 44, 1, 221, 1, 194, 1, 187, 2, 88, 1, 167, 3, 32, 1, 130, 3, 232, 1, 61, 4, 176, 0, 68, 7, 208, 0, 0};
inline constexpr Setting settings[] = {
    {.id = 0x0100, .count = 1, .kind = Kind::Choice, .length = 1, .fallback = default_active, .options = options_active},
    {.id = 0x0110, .count = 3, .kind = Kind::SteeringCurve, .length = 40, .fallback = default_curve},
};
inline constexpr Definition definition = {
    .key = "steering",
    .type = 2,
    .node = 2,
    .can_fault = 0x0010,
    .settings_fault = 0x0020,
    .settings = settings,
};
static_assert(fits(definition));
}  // namespace steering
