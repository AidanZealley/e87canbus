#include <Arduino.h>
#include <Wire.h>
#include <Adafruit_NeoTrellis.h>
#include <nvs.h>
#include <nvs_flash.h>
#include <driver/twai.h>

#include "scene.h"

namespace {

button_pad::Scene scene = button_pad::safe_scene();
Adafruit_NeoTrellis trellis;
bool trellis_ready = false;
uint32_t press_started[button_pad::kButtonCount] = {};
bool press_active[button_pad::kButtonCount] = {};

constexpr int kSdaPin = 32;
constexpr int kSclPin = 33;
// Aidan's provisional 50% ceiling. Measure full-white current before vehicle use.
constexpr uint8_t kBrightnessCeiling = 128;
constexpr uint32_t kFlashMs = 150;
constexpr uint32_t kFlashOffMs = 50;

TrellisCallback on_key(keyEvent event) {
  if (event.bit.EDGE == SEESAW_KEYPAD_EDGE_RISING &&
      event.bit.NUM < button_pad::kButtonCount && scene.buttons[event.bit.NUM].assigned) {
    press_started[event.bit.NUM] = millis();
    press_active[event.bit.NUM] = true;
  }
  return 0;
}

void start_trellis() {
  Wire.begin(kSdaPin, kSclPin);
  if (!trellis.begin()) {
    Serial.println("NeoTrellis unavailable");
    return;
  }
  trellis_ready = true;
  trellis.pixels.setBrightness(kBrightnessCeiling);
  for (unsigned key = 0; key < button_pad::kButtonCount; ++key) {
    trellis.activateKey(key, SEESAW_KEYPAD_EDGE_RISING);
    trellis.registerCallback(key, on_key);
  }
}

uint8_t animation_level(const button_pad::Animation &animation, uint32_t now) {
  switch (animation.type) {
    case button_pad::AnimationType::None:
      return 255;
    case button_pad::AnimationType::Blink:
      return now % (animation.on_ms + animation.off_ms) < animation.on_ms ? 255 : 0;
    case button_pad::AnimationType::Breathe: {
      const uint32_t phase = now % animation.period_ms;
      const uint32_t half = animation.period_ms / 2;
      const uint32_t ramp = phase <= half ? phase : animation.period_ms - phase;
      return animation.minimum +
             (animation.maximum - animation.minimum) * ramp / half;
    }
  }
  return 0;
}

void render_scene(uint32_t now) {
  for (unsigned key = 0; key < button_pad::kButtonCount; ++key) {
    const auto &button = scene.buttons[key];
    if (!button.assigned) {
      trellis.pixels.setPixelColor(key, 0);
      continue;
    }
    uint8_t level;
    const uint32_t press_elapsed = now - press_started[key];
    if (press_active[key] && press_elapsed < kFlashMs) {
      // Briefly extinguish a solid key so its return in the current colour is visible.
      level = press_elapsed < kFlashOffMs ? 0 : 255;
    } else {
      press_active[key] = false;
      level = animation_level(button.animation, now);
    }
    const uint16_t intensity = level * scene.brightness / 255;
    trellis.pixels.setPixelColor(key, button.colour.red * intensity / 255,
                                button.colour.green * intensity / 255,
                                button.colour.blue * intensity / 255);
  }
  trellis.pixels.show();
}

void restore_scene() {
  if (nvs_flash_init_partition("e87cfg") != ESP_OK) return;
  nvs_handle_t handle;
  if (nvs_open_from_partition("e87cfg", "button-pad", NVS_READONLY, &handle) != ESP_OK)
    return;
  size_t length = 0;
  if (nvs_get_blob(handle, "envelope", nullptr, &length) == ESP_OK &&
      length > 0 && length <= button_pad::kMaxEnvelopeBytes) {
    char envelope[button_pad::kMaxEnvelopeBytes];
    if (nvs_get_blob(handle, "envelope", envelope, &length) == ESP_OK &&
        !button_pad::apply_envelope(envelope, length, scene)) {
      Serial.println("Stored scene rejected");
    }
  }
  nvs_close(handle);
}

void start_can() {
  const twai_general_config_t general =
      TWAI_GENERAL_CONFIG_DEFAULT(GPIO_NUM_27, GPIO_NUM_26, TWAI_MODE_LISTEN_ONLY);
  const twai_timing_config_t timing = TWAI_TIMING_CONFIG_100KBITS();
  const twai_filter_config_t filter = TWAI_FILTER_CONFIG_ACCEPT_ALL();
  if (twai_driver_install(&general, &timing, &filter) != ESP_OK ||
      twai_start() != ESP_OK) {
    Serial.println("CAN receive unavailable");
  }
}

void drain_can() {
  // Bound work per loop so local input remains responsive after a CAN burst.
  for (unsigned count = 0; count < 16; ++count) {
    twai_message_t frame;
    if (twai_receive(&frame, 0) != ESP_OK) break;
    if (frame.extd || frame.rtr || frame.data_length_code > 8 || frame.identifier > 0x7ff)
      continue;
    // Valid standard frames are deliberately discarded until a signal is captured.
  }
}

}  // namespace

void setup() {
  Serial.begin(115200);
  restore_scene();
  start_trellis();
  start_can();
}

void loop() {
  static uint32_t last_render = 0;
  if (trellis_ready && millis() - last_render >= 20) {
    trellis.read();
    const uint32_t now = millis();
    render_scene(now);
    last_render = now;
  }
  drain_can();
}
