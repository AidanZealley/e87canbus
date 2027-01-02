// The steering module against a pretend car and a pretend valve.
#include <unity.h>

#include "../pretend_board.h"
#include "steering/steering.h"

namespace {

// A coil on a 12 V supply. Its real resistance and inductance are not known yet, so the tests
// cover a wide range.
struct PretendValve : Valve {
  float ohms = 6;
  float millihenries = 20;
  float amps = 0;
  float duty = 0;
  bool connected = true;
  // A failed driver that is always on.
  bool stuck_on = false;
  std::optional<float> reads;

  float milliamps() override {
    // A hundred small steps make up the millisecond since the last look.
    for (int count = 0; count < 100; ++count) {
      const float volts = 12 * (stuck_on ? 1 : duty);
      amps += (volts - amps * ohms) / (millihenries / 1000) * 0.00001f;
    }
    if (!connected) amps = 0;
    return reads.value_or(amps * 1000);
  }
  void drive(float wanted) override {
    TEST_ASSERT_TRUE(wanted >= 0 && wanted <= 1);
    duty = wanted;
  }
};

struct Bench {
  PretendBoard board;
  PretendValve valve;
  Module module{steering::definition, {0, 1, 0}, board};
  Steering role;
  // What the car reports every 20 ms, in tenths of a km/h. Nothing when it says nothing.
  std::optional<uint16_t> speed;

  explicit Bench(bool with_valve = true) : role(module, with_valve ? &valve : nullptr) {
    clock_ms = 0;
    module.start(role, clock_ms);
    choose(1);
  }
  void choose(uint8_t curve) {
    TEST_ASSERT_TRUE(module.set(steering::setting_active, Data{curve}) == Written::Ok);
  }
  void say(uint16_t decikph) {
    // The top four bits are something else, and are ignored.
    board.hear(0x1a0, {uint8_t(decikph), uint8_t(0xa0 | decikph >> 8), 0, 0, 0, 0, 0, 0});
  }
  void run(uint32_t milliseconds) {
    for (uint32_t count = 0; count < milliseconds; ++count) {
      ++clock_ms;
      if (speed && clock_ms % 20 == 0) say(*speed);
      module.tick(clock_ms);
    }
  }
  // Until the current has settled.
  void drive_at(uint16_t decikph) {
    speed = decikph;
    run(3000);
  }
  void expect_off() {
    TEST_ASSERT_EQUAL_FLOAT(0, role.target());
    TEST_ASSERT_EQUAL_FLOAT(0, valve.duty);
  }
  uint8_t faults() {
    board.usb.clear();
    for (char character : std::string(">22F100*04CA\n")) module.usb_read(character, clock_ms);
    return hex(board.usb.substr(1, 22).c_str())[9];
  }
};

void the_valve_follows_the_curve() {
  Bench bench;
  // Points on the reference curve, and one half way between two of them.
  const std::pair<uint16_t, float> points[] = {{0, 799}, {300, 477}, {375, 460}, {1000, 317}};
  for (const auto &[speed, milliamps] : points) {
    bench.drive_at(speed);
    TEST_ASSERT_FLOAT_WITHIN(1, milliamps, bench.role.target());
    TEST_ASSERT_FLOAT_WITHIN(5, milliamps, bench.valve.amps * 1000);
    TEST_ASSERT_EQUAL(0, bench.faults());
    // Let the next one start from nothing, as 20 to 100 km/h at once would not be believed.
    bench.speed.reset();
    bench.run(3000);
  }
  bench.drive_at(2000);
  bench.expect_off();
}

void no_speed_means_no_assistance() {
  Bench bench;
  bench.run(1000);
  bench.expect_off();
  TEST_ASSERT_EQUAL(steering::fault_speed, bench.faults());

  bench.drive_at(0);
  TEST_ASSERT_TRUE(bench.valve.duty > 0);
  bench.speed.reset();
  bench.run(RoadSpeed::kStaleMs - 20);
  TEST_ASSERT_TRUE(bench.valve.duty > 0);
  bench.run(40);
  bench.expect_off();
  TEST_ASSERT_EQUAL(steering::fault_speed, bench.faults());
}

void impossible_speeds_mean_no_assistance() {
  const std::vector<Data> wrong = {{}, {0x00}, {0xff, 0x0f}, {0xb9, 0x0b}};
  for (const Data &data : wrong) {
    Bench bench;
    bench.drive_at(500);
    TEST_ASSERT_TRUE(bench.valve.duty > 0);
    bench.board.hear(0x1a0, data);
    bench.run(1);
    bench.expect_off();
    // Trusted again once it has made sense for a while.
    bench.run(60);
    bench.expect_off();
    bench.run(100);
    TEST_ASSERT_TRUE(bench.valve.duty > 0);
  }
}

// Read carelessly, each of these is a believable 0 km/h.
void short_messages_are_not_read_as_standing_still() {
  for (const Data &data : {Data{}, Data{0x00}}) {
    Bench bench;
    for (int count = 0; count < 50; ++count) {
      bench.board.hear(0x1a0, data);
      bench.run(20);
      bench.expect_off();
    }
  }
}

void one_wrong_speed_is_not_believed() {
  for (uint16_t glitch : {0, 2000}) {
    Bench bench;
    bench.drive_at(1000);
    bench.say(glitch);
    bench.run(1);
    bench.expect_off();
    bench.run(200);
    TEST_ASSERT_TRUE(bench.role.trust() == RoadSpeed::Trust::Good);
    TEST_ASSERT_TRUE(bench.role.target() <= 317);
  }
}

// The worst mistake would be full assistance at speed.
void a_speed_that_drops_to_zero_and_stays_there_is_never_believed() {
  Bench bench;
  bench.drive_at(1000);
  bench.speed = 0;
  for (int count = 0; count < 20000; ++count) {
    bench.run(1);
    if (count > 20) bench.expect_off();
  }
  TEST_ASSERT_EQUAL(steering::fault_speed, bench.faults());
  bench.speed = 1000;
  bench.run(1000);
  TEST_ASSERT_TRUE(bench.valve.duty > 0);
}

void a_hard_stop_is_believed() {
  Bench bench;
  bench.drive_at(1500);
  // 50 km/h every second, more than tyres manage.
  while (*bench.speed > 0) {
    *bench.speed -= 10;
    bench.run(20);
    TEST_ASSERT_TRUE(bench.role.trust() == RoadSpeed::Trust::Good);
  }
}

void slowing_down_during_a_silence_is_believed() {
  Bench bench;
  bench.drive_at(1000);
  bench.speed.reset();
  bench.run(1500);
  bench.drive_at(300);
  TEST_ASSERT_FLOAT_WITHIN(1, 477, bench.role.target());
}

void assistance_arrives_gradually() {
  Bench bench;
  bench.speed = 0;
  float last = 0;
  for (int count = 0; count < 2000; ++count) {
    bench.run(1);
    TEST_ASSERT_TRUE(bench.role.target() <= last + Steering::kRisePerMs + 0.01f);
    last = bench.role.target();
  }
  TEST_ASSERT_FLOAT_WITHIN(1, 799, last);
}

void assistance_does_not_surge_when_it_returns() {
  Bench bench;
  bench.drive_at(0);
  bench.speed.reset();
  bench.run(1000);
  bench.speed = 0;
  for (int count = 0; count < 2000; ++count) {
    bench.run(1);
    TEST_ASSERT_TRUE(bench.valve.amps * 1000 <= bench.role.target() + 10);
  }
}

void any_likely_valve_is_held_steady() {
  for (float ohms : {4.0f, 8.0f, 12.0f}) {
    for (float millihenries : {5.0f, 20.0f, 80.0f}) {
      Bench bench;
      bench.valve.ohms = ohms;
      bench.valve.millihenries = millihenries;
      bench.speed = 0;
      for (int count = 0; count < 3000; ++count) {
        bench.run(1);
        TEST_ASSERT_TRUE(bench.valve.amps * 1000 < 799 * 1.05f);
        if (count > 2500) TEST_ASSERT_FLOAT_WITHIN(5, 799, bench.valve.amps * 1000);
      }
      TEST_ASSERT_EQUAL(0, bench.faults());
    }
  }
}

void a_broken_valve_is_switched_off_until_restart() {
  struct Case {
    void (*break_it)(PretendValve &);
    void (*mend_it)(PretendValve &);
    uint8_t fault;
  };
  const Case cases[] = {
      {[](PretendValve &valve) { valve.connected = false; },
       [](PretendValve &valve) { valve.connected = true; }, steering::fault_disconnected},
      {[](PretendValve &valve) { valve.ohms = 0.1f; }, [](PretendValve &valve) { valve.ohms = 6; },
       steering::fault_shorted},
      {[](PretendValve &valve) { valve.reads = NAN; },
       [](PretendValve &valve) { valve.reads.reset(); }, steering::fault_shorted},
      // Twelve volts are not enough for the current it needs.
      {[](PretendValve &valve) { valve.ohms = 40; }, [](PretendValve &valve) { valve.ohms = 6; },
       steering::fault_mismatch},
  };
  for (const Case &wrong : cases) {
    Bench bench;
    bench.drive_at(0);
    TEST_ASSERT_EQUAL(0, bench.faults());
    wrong.break_it(bench.valve);
    bench.run(1500);
    bench.expect_off();
    TEST_ASSERT_EQUAL(wrong.fault, bench.faults());
    wrong.mend_it(bench.valve);
    bench.run(3000);
    bench.expect_off();
    TEST_ASSERT_EQUAL(wrong.fault, bench.faults());
  }
}

// Software cannot switch this one off, but it must say so.
void a_driver_stuck_on_is_reported() {
  Bench bench;
  bench.choose(0);
  bench.speed = 0;
  bench.valve.ohms = 15;
  bench.valve.stuck_on = true;
  bench.run(1000);
  TEST_ASSERT_EQUAL(steering::fault_mismatch, bench.faults());
}

void a_button_can_choose_the_curve() {
  Bench bench;
  bench.choose(0);
  bench.drive_at(0);
  bench.expect_off();
  // The same bytes as the actions in modules/steering.toml.
  const uint8_t before = bench.module.settings().revision();
  bench.board.hear(0x732, {0x01, 0x01});
  bench.run(3000);
  TEST_ASSERT_FLOAT_WITHIN(1, 799, bench.role.target());
  TEST_ASSERT_EQUAL(before + 1, bench.module.settings().revision());
  for (const Data &nonsense : {Data{0x01, 0x04}, Data{0x01}, Data{0x02, 0x02}, Data{}}) {
    bench.board.hear(0x732, nonsense);
    bench.run(10);
    TEST_ASSERT_EQUAL(1, bench.module.settings().get(steering::setting_active)[0]);
  }
  bench.board.hear(0x732, {0x01, 0x00});
  bench.run(2);
  bench.expect_off();
}

void the_bench_build_reports_and_drives_nothing() {
  Bench bench(false);
  bench.drive_at(0);
  TEST_ASSERT_FLOAT_WITHIN(1, 799, bench.role.target());
  TEST_ASSERT_EQUAL_FLOAT(0, bench.valve.duty);
  TEST_ASSERT_EQUAL(0, bench.faults());
}

}  // namespace

void setUp() {}
void tearDown() {}

int main() {
  UNITY_BEGIN();
  RUN_TEST(the_valve_follows_the_curve);
  RUN_TEST(no_speed_means_no_assistance);
  RUN_TEST(impossible_speeds_mean_no_assistance);
  RUN_TEST(short_messages_are_not_read_as_standing_still);
  RUN_TEST(one_wrong_speed_is_not_believed);
  RUN_TEST(a_speed_that_drops_to_zero_and_stays_there_is_never_believed);
  RUN_TEST(a_hard_stop_is_believed);
  RUN_TEST(slowing_down_during_a_silence_is_believed);
  RUN_TEST(assistance_arrives_gradually);
  RUN_TEST(assistance_does_not_surge_when_it_returns);
  RUN_TEST(any_likely_valve_is_held_steady);
  RUN_TEST(a_broken_valve_is_switched_off_until_restart);
  RUN_TEST(a_driver_stuck_on_is_reported);
  RUN_TEST(a_button_can_choose_the_curve);
  RUN_TEST(the_bench_build_reports_and_drives_nothing);
  return UNITY_END();
}
