// Big-endian numbers and the CRC both formats use.
#pragma once

#include <array>
#include <cstring>

#include "definition.h"

constexpr uint16_t read_u16(Bytes bytes, size_t at) { return bytes[at] << 8 | bytes[at + 1]; }

// Builds a message in place. Too much marks it as overflowed instead of writing past the end.
template <size_t N>
class Message {
 public:
  void add(uint8_t byte) {
    if (size_ < N) bytes_[size_++] = byte;
    else overflowed_ = true;
  }
  void add_u16(uint16_t value) {
    add(value >> 8);
    add(value & 0xff);
  }
  void add_u32(uint32_t value) {
    add_u16(value >> 16);
    add_u16(value & 0xffff);
  }
  void add(Bytes bytes) {
    for (uint8_t byte : bytes) add(byte);
  }
  void clear() {
    size_ = 0;
    overflowed_ = false;
  }

  static constexpr size_t capacity() { return N; }
  Bytes bytes() const { return {bytes_.data(), size_}; }
  bool overflowed() const { return overflowed_; }

 private:
  std::array<uint8_t, N> bytes_{};
  size_t size_ = 0;
  bool overflowed_ = false;
};

// CRC-16/CCITT-FALSE.
constexpr uint16_t crc16(Bytes bytes) {
  uint16_t crc = 0xffff;
  for (uint8_t byte : bytes) {
    crc ^= byte << 8;
    for (int bit = 0; bit < 8; ++bit) crc = crc & 0x8000 ? crc << 1 ^ 0x1021 : crc << 1;
  }
  return crc;
}
