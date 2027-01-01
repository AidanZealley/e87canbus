// The WeAct CAN485 board. See docs/hardware/module-board.md for the pins.
#pragma once

#ifdef ARDUINO

#include <esp_twai.h>
#include <freertos/FreeRTOS.h>
#include <freertos/queue.h>

#include <atomic>

#include "module.h"

class EspBoard : public Board {
 public:
  explicit EspBoard(const Definition &definition) : definition_(definition) {}

  // Call these two from `setup` and `loop`.
  void start(Module &module, Role &role);
  void run(Module &module);

  void open_can(Access access) override;
  void transmit(const Frame &frame) override;
  void rejoin_bus() override;
  bool next(CanEvent &event) override;
  size_t load(std::span<uint8_t> record) override;
  bool save(Bytes record) override;
  void usb_write(const char *text, size_t length) override;
  Bytes serial_number() override;
  void restart() override;

  // At the board's 12 V input.
  static uint32_t supply_millivolts();

 private:
  enum class Attempt : uint8_t { None, Waiting, Sent, NotSent };
  enum class Bus : uint8_t { On, Off };

  static bool on_receive(twai_node_handle_t, const twai_rx_done_event_data_t *, void *self);
  static bool on_sent(twai_node_handle_t, const twai_tx_done_event_data_t *, void *self);
  static bool on_state(twai_node_handle_t, const twai_state_change_event_data_t *, void *self);
  void finish(Attempt result);

  const Definition &definition_;
  twai_node_handle_t can_ = nullptr;
  Access access_ = Access::Listen;
  QueueHandle_t received_ = nullptr;

  // Written by the controller's interrupt. Separate from the queue, so a flood of frames cannot
  // crowd them out.
  std::atomic<Attempt> attempt_{Attempt::None};
  std::atomic<Bus> bus_{Bus::On};
  std::atomic<uint32_t> lost_{0};

  // The driver reads these until the attempt ends.
  twai_frame_t sending_ = {};
  uint8_t sending_data_[8] = {};
  uint32_t attempted_at_ = 0;

  Bus reported_bus_ = Bus::On;
  uint32_t reported_lost_ = 0;
  char serial_number_[13] = {};
};

#endif
