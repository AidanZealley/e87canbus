#ifdef ARDUINO

#include "esp_board.h"

#include <Arduino.h>
#include <Preferences.h>
#include <esp_twai_onchip.h>

#include <cstdarg>

namespace {
constexpr gpio_num_t kCanReceive = GPIO_NUM_26;
constexpr gpio_num_t kCanTransmit = GPIO_NUM_27;
constexpr uint8_t kSupplyPin = 36;
// The input is divided by resistors of 51k, 510k and 51k, and measured across the last.
constexpr uint32_t kSupplyDivider = 12;
constexpr uint32_t kCanBitrate = 100'000;
constexpr size_t kReceiveQueue = 64;
// A frame that could not even start by now means the controller is stuck.
constexpr uint32_t kStuckMs = 100;
constexpr char kRecordKey[] = "settings";

std::atomic<uint32_t> dropped_lines{0};
}  // namespace

void log_line(const char *format, ...) {
  char line[160];
  va_list arguments;
  va_start(arguments, format);
  const int wanted = vsnprintf(line, sizeof(line) - 1, format, arguments);
  va_end(arguments);
  if (wanted < 0) return;
  size_t length = std::min<size_t>(wanted, sizeof(line) - 2);
  line[length++] = '\n';
  if (size_t(Serial.availableForWrite()) < length) {
    ++dropped_lines;
    return;
  }
  Serial.write(line, length);
}

extern "C" uint32_t isotp_user_get_us() { return micros(); }

void EspBoard::start(Module &module, Role &role) {
  // Room for a whole request, and for a burst of log lines.
  Serial.setRxBufferSize(1024);
  Serial.setTxBufferSize(4096);
  Serial.begin(protocol::usb_baud);
  snprintf(serial_number_, sizeof(serial_number_), "%012llX", ESP.getEfuseMac());
  received_ = xQueueCreate(kReceiveQueue, sizeof(Frame));
  module.start(role, millis());
  // Restarts the board if `run` is not called for five seconds.
  enableLoopWDT();
}

void EspBoard::run(Module &module) {
  while (Serial.available() > 0) module.usb_read(Serial.read(), millis());
  module.tick(millis());
  if (const uint32_t dropped = dropped_lines.exchange(0)) {
    log_line("%u log lines did not fit", unsigned(dropped));
  }
  vTaskDelay(1);
}

void EspBoard::open_can(Access access) {
  if (can_) {
    twai_node_disable(can_);
    twai_node_delete(can_);
    can_ = nullptr;
  }
  access_ = access;
  attempt_ = Attempt::None;
  bus_ = reported_bus_ = Bus::On;
  xQueueReset(received_);

  twai_onchip_node_config_t config = {};
  config.io_cfg.tx = kCanTransmit;
  config.io_cfg.rx = kCanReceive;
  config.io_cfg.quanta_clk_out = GPIO_NUM_NC;
  config.io_cfg.bus_off_indicator = GPIO_NUM_NC;
  config.bit_timing.bitrate = kCanBitrate;
  // One attempt at a time. `Outbox` decides whether to try again, so nothing is sent late.
  config.fail_retry_cnt = 0;
  config.tx_queue_depth = 1;
  config.flags.enable_listen_only = access == Access::Listen;

  twai_event_callbacks_t callbacks = {};
  callbacks.on_rx_done = on_receive;
  callbacks.on_tx_done = on_sent;
  callbacks.on_state_change = on_state;

  esp_err_t error = twai_new_node_onchip(&config, &can_);
  if (error == ESP_OK) error = twai_node_register_event_callbacks(can_, &callbacks, this);
  if (error == ESP_OK) error = twai_node_enable(can_);
  if (error != ESP_OK) log_line("CAN: could not start, %s", esp_err_to_name(error));
}

void EspBoard::transmit(const Frame &frame) {
  std::copy_n(frame.data, sizeof(sending_data_), sending_data_);
  sending_ = {};
  sending_.header.id = frame.id;
  sending_.header.dlc = frame.length;
  sending_.buffer = sending_data_;
  sending_.buffer_len = frame.length;
  attempted_at_ = millis();
  attempt_ = Attempt::Waiting;
  // `open_can` never leaves a silent controller able to send, and this never asks it to.
  const bool asked = access_ != Access::Listen && can_ &&
                     twai_node_transmit(can_, &sending_, 0) == ESP_OK;
  if (!asked) finish(Attempt::NotSent);
}

void EspBoard::rejoin_bus() {
  if (can_) twai_node_recover(can_);
}

bool EspBoard::next(CanEvent &event) {
  const Attempt attempt = attempt_;
  if (attempt == Attempt::Waiting && since(attempted_at_, millis()) > kStuckMs) {
    log_line("CAN: the controller was stuck");
    open_can(access_);
    event.type = CanEvent::Type::NotSent;
    return true;
  }
  if (attempt == Attempt::Sent || attempt == Attempt::NotSent) {
    attempt_ = Attempt::None;
    event.type = attempt == Attempt::Sent ? CanEvent::Type::Sent : CanEvent::Type::NotSent;
    return true;
  }
  if (const Bus bus = bus_; bus != reported_bus_) {
    reported_bus_ = bus;
    event.type = bus == Bus::Off ? CanEvent::Type::BusOff : CanEvent::Type::Rejoined;
    return true;
  }
  if (const uint32_t lost = lost_; lost != reported_lost_) {
    log_line("CAN: %u received frames did not fit", unsigned(lost - reported_lost_));
    reported_lost_ = lost;
  }
  event.type = CanEvent::Type::Heard;
  return xQueueReceive(received_, &event.frame, 0) == pdTRUE;
}

bool EspBoard::on_receive(twai_node_handle_t node, const twai_rx_done_event_data_t *, void *context) {
  auto &self = *static_cast<EspBoard *>(context);
  Frame frame;
  twai_frame_t received = {};
  received.buffer = frame.data;
  received.buffer_len = sizeof(frame.data);
  if (twai_node_receive_from_isr(node, &received) != ESP_OK) return false;
  // The car uses neither of these.
  if (received.header.ide || received.header.rtr) return false;
  frame.id = received.header.id;
  frame.length = std::min<uint16_t>(received.header.dlc, 8);
  BaseType_t woken = pdFALSE;
  if (xQueueSendFromISR(self.received_, &frame, &woken) != pdTRUE) ++self.lost_;
  return woken == pdTRUE;
}

bool EspBoard::on_sent(twai_node_handle_t, const twai_tx_done_event_data_t *event, void *context) {
  static_cast<EspBoard *>(context)->finish(event->is_tx_success ? Attempt::Sent
                                                                : Attempt::NotSent);
  return false;
}

bool EspBoard::on_state(twai_node_handle_t, const twai_state_change_event_data_t *event,
                        void *context) {
  auto &self = *static_cast<EspBoard *>(context);
  if (event->new_sta == TWAI_ERROR_BUS_OFF) {
    self.bus_ = Bus::Off;
    self.finish(Attempt::NotSent);
  } else if (event->old_sta == TWAI_ERROR_BUS_OFF) {
    self.bus_ = Bus::On;
  }
  return false;
}

// Only the first outcome of an attempt counts.
void EspBoard::finish(Attempt result) {
  Attempt waiting = Attempt::Waiting;
  attempt_.compare_exchange_strong(waiting, result);
}

// Each module has its own namespace, so changing a board's firmware never misreads old settings.
size_t EspBoard::load(std::span<uint8_t> record) {
  Preferences flash;
  // Fails when nothing has ever been saved.
  if (!flash.begin(definition_.key, true)) return 0;
  const size_t length = flash.getBytesLength(kRecordKey);
  if (length > record.size()) {
    // Cannot be one of ours. A single wrong byte says so.
    record[0] = 0;
    return 1;
  }
  return length == 0 ? 0 : flash.getBytes(kRecordKey, record.data(), record.size());
}

bool EspBoard::save(Bytes record) {
  Preferences flash;
  return flash.begin(definition_.key, false) &&
         flash.putBytes(kRecordKey, record.data(), record.size()) == record.size();
}

void EspBoard::usb_write(const char *text, size_t length) { Serial.write(text, length); }

Bytes EspBoard::serial_number() {
  return {reinterpret_cast<const uint8_t *>(serial_number_), sizeof(serial_number_) - 1};
}

void EspBoard::restart() {
  log_line("restarting");
  Serial.flush();
  ESP.restart();
}

uint32_t EspBoard::supply_millivolts() { return analogReadMilliVolts(kSupplyPin) * kSupplyDivider; }

#endif
