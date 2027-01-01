// UDS messages as text lines. Defined in crates/core/src/module/usb.rs.
#pragma once

#include "../../../generated/protocol.h"
#include "bytes.h"

// Turns characters into requests. Anything that is not a whole, undamaged request is dropped, and
// the laptop asks again.
class UsbReader {
 public:
  // True when `request` holds a new one.
  bool read(char character) {
    if (character == '\n' || character == '\r') {
      const bool whole = length_ > 0 && length_ < sizeof(line_) && parse();
      length_ = 0;
      return whole;
    }
    // One past the end marks a line that is too long.
    if (length_ < sizeof(line_)) line_[length_++] = character;
    return false;
  }

  Bytes request() const { return request_.bytes(); }

 private:
  static constexpr int digit(char character) {
    if (character >= '0' && character <= '9') return character - '0';
    if (character >= 'A' && character <= 'F') return character - 'A' + 10;
    if (character >= 'a' && character <= 'f') return character - 'a' + 10;
    return -1;
  }

  bool parse() {
    // `>`, two digits for each byte, `*` and four digits.
    if (line_[0] != '>' || length_ < 8 || length_ % 2 != 0 || line_[length_ - 5] != '*') return false;
    request_.clear();
    for (size_t at = 1; at < length_ - 5; at += 2) {
      const int high = digit(line_[at]), low = digit(line_[at + 1]);
      if (high < 0 || low < 0) return false;
      request_.add(high << 4 | low);
    }
    uint16_t check = 0;
    for (size_t at = length_ - 4; at < length_; ++at) {
      const int value = digit(line_[at]);
      if (value < 0) return false;
      check = check << 4 | value;
    }
    return !request_.overflowed() && check == crc16(request_.bytes());
  }

  char line_[protocol::max_message * 2 + 8];
  size_t length_ = 0;
  Message<protocol::max_message> request_;
};

using UsbText = std::array<char, protocol::max_message * 2 + 8>;

// Returns the length of the line written to `out`, which includes the new line.
inline size_t usb_response(Bytes message, UsbText &out) {
  constexpr char digits[] = "0123456789ABCDEF";
  size_t at = 0;
  out[at++] = '<';
  for (uint8_t byte : message) {
    out[at++] = digits[byte >> 4];
    out[at++] = digits[byte & 0xf];
  }
  out[at++] = '*';
  const uint16_t check = crc16(message);
  for (int shift = 12; shift >= 0; shift -= 4) out[at++] = digits[check >> shift & 0xf];
  out[at++] = '\n';
  return at;
}
