// Generated. See crates/core/tests/firmware_headers.rs.
#pragma once

#include <definition.h>

namespace button_pad {
inline constexpr uint16_t setting_brightness = 0x0100;
inline constexpr uint16_t setting_button = 0x0200;
inline constexpr uint16_t reading_uptime = 0x0300;
inline constexpr uint16_t reading_supply = 0x0301;
inline constexpr uint16_t fault_panel = 0x0001;
inline constexpr uint16_t fault_can = 0x0002;
inline constexpr uint16_t fault_settings = 0x0004;
inline constexpr uint8_t default_brightness[] = {64};
inline constexpr uint8_t default_button[] = {0};
inline constexpr Setting settings[] = {
    {.id = 0x0100, .count = 1, .kind = Kind::Unsigned, .length = 1, .fallback = default_brightness, .min = 0, .max = 128},
    {.id = 0x0200, .count = 16, .kind = Kind::Button, .length = 0, .fallback = default_button},
};
inline constexpr Definition definition = {
    .key = "button-pad",
    .type = 1,
    .node = 1,
    .can_fault = 0x0002,
    .settings_fault = 0x0004,
    .settings = settings,
};
static_assert(fits(definition));
}  // namespace button_pad
