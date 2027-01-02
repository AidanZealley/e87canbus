// The WeAct CAN485 board. See docs/hardware/module-board.md for the pins.
#pragma once

#ifdef ARDUINO

#include <esp_app_desc.h>
#include <esp_twai.h>
#include <freertos/FreeRTOS.h>
#include <freertos/queue.h>

#include <atomic>
#include <bit>
#include <string_view>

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

// What the built file says it is. The laptop reads this before it installs the file, and refuses one
// that does not name the module it is for. Every module's main.cpp must define it, with `describe`:
// otherwise the one in Arduino's libraries is used, which describes those libraries.
extern "C" const esp_app_desc_t esp_app_desc __attribute__((section(".rodata_desc")));

consteval esp_app_desc_t describe(const Definition &definition, Version version) {
  esp_app_desc_t out = {};
  out.magic_word = ESP_APP_DESC_MAGIC_WORD;
  const auto number = text(version);
  std::string_view(number.data()).copy(out.version, sizeof out.version - 1);
  const std::string_view key = definition.key;
  // Stops the build, as this only runs while compiling.
  if (key.size() >= sizeof out.project_name) throw "the module's key is too long";
  key.copy(out.project_name, sizeof out.project_name);
  std::string_view(__TIME__).copy(out.time, sizeof out.time - 1);
  std::string_view(__DATE__).copy(out.date, sizeof out.date - 1);
  std::string_view(IDF_VER).copy(out.idf_ver, sizeof out.idf_ver - 1);
  // The bootloader checks these. They are what the one in Arduino's libraries says.
  out.min_efuse_blk_rev_full = CONFIG_ESP_EFUSE_BLOCK_REV_MIN_FULL;
  out.max_efuse_blk_rev_full = CONFIG_ESP_EFUSE_BLOCK_REV_MAX_FULL;
  out.mmu_page_size = std::countr_zero(unsigned(CONFIG_MMU_PAGE_SIZE));
  return out;
}

#endif
