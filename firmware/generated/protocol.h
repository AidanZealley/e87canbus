// Generated. See crates/core/tests/firmware_headers.rs.
#pragma once

#include <cstddef>
#include <cstdint>

namespace protocol {
inline constexpr uint8_t version = 1;
inline constexpr uint16_t announce_base = 0x0700;
inline constexpr uint16_t request_base = 0x0710;
inline constexpr uint16_t response_base = 0x0720;
inline constexpr uint16_t command_base = 0x0730;
inline constexpr uint16_t identity_id = 0xf100;
inline constexpr uint16_t module_key_id = 0xf197;
inline constexpr uint16_t serial_number_id = 0xf18c;
inline constexpr uint16_t node_id = 0xf101;
inline constexpr uint16_t access_id = 0x0001;
inline constexpr uint16_t saved = 0x8000;
inline constexpr uint16_t first_defined_id = 0x0100;
inline constexpr uint16_t last_defined_id = 0x6fff;
inline constexpr uint8_t revisions = 32;
inline constexpr uint16_t save = 0x0201;
inline constexpr uint16_t revert = 0x0202;
inline constexpr uint16_t defaults = 0x0203;
inline constexpr uint8_t unsupported = 0x0011;
inline constexpr uint8_t wrong_length = 0x0013;
inline constexpr uint8_t wrong_conditions = 0x0022;
inline constexpr uint8_t out_of_range = 0x0031;
inline constexpr uint8_t storage_failed = 0x0072;
inline constexpr size_t max_message = 256;
inline constexpr uint32_t block_size = 8;
inline constexpr uint32_t usb_baud = 115200;
inline constexpr uint8_t button_format = 1;
inline constexpr size_t button_header = 20;
inline constexpr size_t button_step = 13;
inline constexpr size_t max_steps = 4;
inline constexpr uint32_t rule_fresh_ms = 1000;
inline constexpr uint32_t shortest_round_ms = 10;
inline constexpr size_t curve_points = 10;
inline constexpr uint16_t max_milliamps = 860;
inline constexpr uint16_t max_decikph = 3000;
inline constexpr uint16_t road_speed_id = 0x01a0;
}  // namespace protocol
