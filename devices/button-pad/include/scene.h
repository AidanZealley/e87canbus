#pragma once

#include <ArduinoJson.h>

#include <cstddef>
#include <cstdint>
#include <cstring>

namespace button_pad {

constexpr size_t kButtonCount = 16;
constexpr size_t kMaxEnvelopeBytes = 4096;

struct Colour {
  uint8_t red = 0;
  uint8_t green = 0;
  uint8_t blue = 0;
};

enum class AnimationType : uint8_t { None, Breathe, Blink };

struct Animation {
  AnimationType type = AnimationType::None;
  uint16_t period_ms = 0;
  uint16_t minimum = 0;
  uint16_t maximum = 0;
  uint16_t on_ms = 0;
  uint16_t off_ms = 0;
};

struct Button {
  bool assigned = false;
  Colour colour;
  Animation animation;
};

struct Scene {
  uint64_t generation = 0;
  uint8_t brightness = 0;
  Button buttons[kButtonCount];
};

inline Scene safe_scene() { return {}; }

inline bool keys_match(JsonObjectConst object, const char *const *keys, size_t count) {
  if (object.size() != count) return false;
  for (size_t i = 0; i < count; ++i) {
    if (object[keys[i]].isUnbound()) return false;
  }
  return true;
}

inline bool unsigned_integer(JsonVariantConst value, uint64_t maximum, uint64_t &result) {
  if (value.is<bool>() || !value.is<JsonInteger>()) return false;
  const JsonInteger number = value.as<JsonInteger>();
  if (number < 0 || static_cast<uint64_t>(number) > maximum) return false;
  result = static_cast<uint64_t>(number);
  return true;
}

inline bool bounded(JsonVariantConst value, uint64_t minimum, uint64_t maximum,
                    uint16_t &result) {
  uint64_t number;
  if (!unsigned_integer(value, maximum, number) || number < minimum) return false;
  result = static_cast<uint16_t>(number);
  return true;
}

inline bool parse_animation(JsonVariantConst value, Animation &animation) {
  if (value.isNull()) return true;
  if (!value.is<JsonObjectConst>()) return false;
  const JsonObjectConst object = value.as<JsonObjectConst>();
  if (!object["type"].is<const char *>()) return false;
  const char *type = object["type"].as<const char *>();
  if (std::strcmp(type, "breathe") == 0) {
    const char *keys[] = {"type", "period_ms", "minimum", "maximum"};
    if (!keys_match(object, keys, 4) ||
        !bounded(object["period_ms"], 250, 10000, animation.period_ms) ||
        !bounded(object["minimum"], 0, 255, animation.minimum) ||
        !bounded(object["maximum"], 0, 255, animation.maximum) ||
        animation.minimum > animation.maximum) return false;
    animation.type = AnimationType::Breathe;
    return true;
  }
  if (std::strcmp(type, "blink") == 0) {
    const char *keys[] = {"type", "on_ms", "off_ms"};
    if (!keys_match(object, keys, 3) ||
        !bounded(object["on_ms"], 1, 10000, animation.on_ms) ||
        !bounded(object["off_ms"], 1, 10000, animation.off_ms)) return false;
    animation.type = AnimationType::Blink;
    return true;
  }
  return false;
}

inline bool parse_button(JsonVariantConst value, Button &button) {
  if (!value.is<JsonObjectConst>()) return false;
  const JsonObjectConst object = value.as<JsonObjectConst>();
  const char *keys[] = {"assigned", "colour", "animation"};
  if (!keys_match(object, keys, 3) || !object["assigned"].is<bool>() ||
      !object["colour"].is<JsonArrayConst>()) return false;
  const JsonArrayConst colour = object["colour"].as<JsonArrayConst>();
  if (colour.size() != 3) return false;
  uint16_t channels[3];
  for (size_t i = 0; i < 3; ++i) {
    if (!bounded(colour[i], 0, 255, channels[i])) return false;
  }
  button.assigned = object["assigned"].as<bool>();
  button.colour.red = static_cast<uint8_t>(channels[0]);
  button.colour.green = static_cast<uint8_t>(channels[1]);
  button.colour.blue = static_cast<uint8_t>(channels[2]);
  return parse_animation(object["animation"], button.animation);
}

// Parse into a temporary scene. A failed document cannot alter the active scene.
inline bool apply_envelope(const char *json, size_t length, Scene &active) {
  if (!json || length == 0 || length > kMaxEnvelopeBytes) return false;
  JsonDocument document;
  if (deserializeJson(document, json, length) != DeserializationError::Ok ||
      !document.is<JsonObject>()) return false;
  const JsonObjectConst envelope = document.as<JsonObjectConst>();
  const char *envelope_keys[] = {"generation", "configuration"};
  if (!keys_match(envelope, envelope_keys, 2) ||
      !envelope["configuration"].is<JsonObjectConst>()) return false;

  Scene next;
  if (!unsigned_integer(envelope["generation"], 9007199254740991ULL, next.generation))
    return false;
  const JsonObjectConst configuration = envelope["configuration"].as<JsonObjectConst>();
  const char *scene_keys[] = {"schema_version", "brightness", "buttons"};
  uint64_t version;
  uint16_t brightness;
  if (!keys_match(configuration, scene_keys, 3) ||
      !unsigned_integer(configuration["schema_version"], 1, version) || version != 1 ||
      !bounded(configuration["brightness"], 0, 255, brightness) ||
      !configuration["buttons"].is<JsonArrayConst>()) return false;
  next.brightness = static_cast<uint8_t>(brightness);
  const JsonArrayConst buttons = configuration["buttons"].as<JsonArrayConst>();
  if (buttons.size() != kButtonCount) return false;
  for (size_t i = 0; i < kButtonCount; ++i) {
    if (!parse_button(buttons[i], next.buttons[i])) return false;
  }
  active = next;
  return true;
}

}  // namespace button_pad
