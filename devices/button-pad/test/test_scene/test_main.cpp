#include <unity.h>

#include <string>

#include "scene.h"

using button_pad::Scene;

std::string valid_envelope() {
  std::string buttons;
  for (int i = 0; i < 16; ++i) {
    if (i) buttons += ',';
    buttons +=
        R"({"assigned":true,"colour":[1,2,3],"animation":{"type":"blink","on_ms":100,"off_ms":100}})";
  }
  return R"({"generation":42,"configuration":{"schema_version":1,"brightness":255,"buttons":[)" +
         buttons + "]}}";
}

void test_complete_scene_applies() {
  Scene scene = button_pad::safe_scene();
  const std::string json = valid_envelope();
  TEST_ASSERT_TRUE(button_pad::apply_envelope(json.data(), json.size(), scene));
  TEST_ASSERT_EQUAL_UINT64(42, scene.generation);
  TEST_ASSERT_EQUAL_UINT8(255, scene.brightness);
  TEST_ASSERT_TRUE(scene.buttons[15].assigned);
  TEST_ASSERT_EQUAL_UINT8(3, scene.buttons[15].colour.blue);
  TEST_ASSERT_EQUAL(button_pad::AnimationType::Blink, scene.buttons[15].animation.type);
}

void test_invalid_entry_preserves_prior_scene() {
  Scene scene = button_pad::safe_scene();
  const std::string valid = valid_envelope();
  TEST_ASSERT_TRUE(button_pad::apply_envelope(valid.data(), valid.size(), scene));
  std::string invalid = valid;
  const size_t last = invalid.rfind(R"("off_ms":100)");
  TEST_ASSERT_NOT_EQUAL(std::string::npos, last);
  invalid.replace(last, sizeof(R"("off_ms":100)") - 1, R"("off_ms":0)");
  TEST_ASSERT_FALSE(button_pad::apply_envelope(invalid.data(), invalid.size(), scene));
  TEST_ASSERT_EQUAL_UINT64(42, scene.generation);
  TEST_ASSERT_EQUAL_UINT8(255, scene.brightness);
  TEST_ASSERT_EQUAL_UINT16(100, scene.buttons[15].animation.off_ms);
}

void test_extra_field_rejects_whole_envelope() {
  Scene scene = button_pad::safe_scene();
  std::string invalid = valid_envelope();
  invalid.insert(invalid.size() - 1, R"(,"unknown":true)");
  TEST_ASSERT_FALSE(button_pad::apply_envelope(invalid.data(), invalid.size(), scene));
  TEST_ASSERT_EQUAL_UINT8(0, scene.brightness);
}

int main() {
  UNITY_BEGIN();
  RUN_TEST(test_complete_scene_applies);
  RUN_TEST(test_invalid_entry_preserves_prior_scene);
  RUN_TEST(test_extra_field_rejects_whole_envelope);
  return UNITY_END();
}
