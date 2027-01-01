// A board that exists only in a test: a bus that acknowledges or does not, and flash to damage.
#pragma once

// Include this from one file only: it defines what hardware would.
#include <module.h>

#include <cstdarg>
#include <cstdio>
#include <deque>
#include <string>
#include <vector>

inline uint32_t clock_ms = 0;
extern "C" uint32_t isotp_user_get_us() { return clock_ms * 1000; }

inline std::vector<std::string> log_lines;
void log_line(const char *format, ...) {
  char line[200];
  va_list arguments;
  va_start(arguments, format);
  vsnprintf(line, sizeof(line), format, arguments);
  va_end(arguments);
  log_lines.push_back(line);
}

using Data = std::vector<uint8_t>;
inline Data data_of(Bytes bytes) { return {bytes.begin(), bytes.end()}; }

// "0322F197" as bytes.
inline Data hex(const char *text) {
  Data bytes;
  for (; *text; text += 2) {
    unsigned byte;
    sscanf(text, "%2x", &byte);
    bytes.push_back(byte);
  }
  return bytes;
}

struct PretendBoard : Board {
  // Whether anyone is there to acknowledge.
  bool acknowledged = true;
  Access access = Access::Listen;
  int times_opened = 0;
  int attempts = 0;
  int rejoins = 0;
  bool restarted = false;
  bool flash_works = true;
  std::vector<Frame> sent;
  std::deque<CanEvent> events;
  Data flash;
  std::string usb;

  void open_can(Access wanted) override {
    access = wanted;
    ++times_opened;
    events.clear();
  }
  void transmit(const Frame &frame) override {
    ++attempts;
    if (acknowledged) sent.push_back(frame);
    events.push_back({acknowledged ? CanEvent::Type::Sent : CanEvent::Type::NotSent});
  }
  void rejoin_bus() override { ++rejoins; }
  bool next(CanEvent &event) override {
    if (events.empty()) return false;
    event = events.front();
    events.pop_front();
    return true;
  }
  size_t load(std::span<uint8_t> record) override {
    std::copy(flash.begin(), flash.end(), record.begin());
    return flash.size();
  }
  bool save(Bytes record) override {
    if (flash_works) flash = data_of(record);
    return flash_works;
  }
  void usb_write(const char *text, size_t length) override { usb.append(text, length); }
  Bytes serial_number() override {
    static constexpr uint8_t serial[] = {'T', 'E', 'S', 'T'};
    return serial;
  }
  void restart() override { restarted = true; }

  void hear(uint16_t id, const Data &data) {
    events.push_back({CanEvent::Type::Heard, Frame(id, data)});
  }
  // The data of every frame sent with this id.
  std::vector<Data> sent_as(uint16_t id) const {
    std::vector<Data> found;
    for (const Frame &frame : sent) {
      if (frame.id == id) found.push_back(data_of(frame.bytes()));
    }
    return found;
  }
};
