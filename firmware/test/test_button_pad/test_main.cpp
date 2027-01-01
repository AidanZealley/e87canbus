// The whole button pad except its button board, which is pretended here.
#include <unity.h>

#include "../pretend_board.h"
#include "button-pad/pad.h"

namespace {

struct PretendPanel : Panel {
  std::deque<PanelReport> reports;
  Picture picture;

  bool next(PanelReport &report) override {
    if (reports.empty()) return false;
    report = reports.front();
    reports.pop_front();
    return true;
  }
  void show(const Picture &shown) override { picture = shown; }
};

struct Sent {
  uint32_t at;
  uint16_t id;
  Data data;
  bool operator==(const Sent &) const = default;
};

// The same bytes as `the_button_layout_is_fixed` in crates/core/src/action.rs: DSC off, blocked
// while 0x19E says it is intervening.
const Data kDscOff = {0x01, 255,  80,   0, 0, 0, 2, 1, 0x01, 0x9E, 0, 0x07, 0, 1, 0, 0,
                      0,    0,    0,    0, 0x03, 0x98, 2, 0xCF, 0xE7, 0, 0, 0, 0, 0, 0, 0, 20};

struct ButtonSpec {
  Trigger trigger = Trigger::Press;
  uint8_t repeat = 1;
  Data lit_when = Data(6);
  Style style = Style::Solid;
};

// A button whose steps send `id` with 1, 2, 3... each followed by `waits`.
Data button(uint16_t id, const std::vector<uint8_t> &waits, const ButtonSpec &spec = {}) {
  Data bytes = {1, 255, 255, 255, uint8_t(spec.style), uint8_t(spec.trigger), spec.repeat,
                uint8_t(waits.size())};
  bytes.resize(14);
  bytes.insert(bytes.end(), spec.lit_when.begin(), spec.lit_when.end());
  for (size_t index = 0; index < waits.size(); ++index) {
    Data step = {uint8_t(id >> 8), uint8_t(id), 1, uint8_t(index + 1), 0, 0, 0, 0, 0, 0, 0, 0,
                 waits[index]};
    bytes.insert(bytes.end(), step.begin(), step.end());
  }
  return bytes;
}

struct Bench {
  PretendBoard board;
  PretendPanel panel;
  Module module{button_pad::definition, {0, 1, 0}, board};
  Pad pad{module, panel, [] { return 12340u; }};
  uint16_t held = 0;
  bool plugged_in = true;
  std::vector<Sent> sent;

  explicit Bench(Access access = Access::Car) {
    Settings settings(button_pad::definition);
    settings.set_access(access);
    Settings::Record record;
    settings.record(record);
    board.flash = data_of(record.bytes());
    clock_ms = 0;
    log_lines.clear();
    module.start(pad, clock_ms);
    run(100);
  }

  void run(uint32_t milliseconds) {
    for (uint32_t count = 0; count < milliseconds; ++count) {
      ++clock_ms;
      if (clock_ms % 20 == 0) report(0);
      const size_t before = board.sent.size();
      module.tick(clock_ms);
      for (size_t at = before; at < board.sent.size(); ++at) {
        const Frame &frame = board.sent[at];
        if (frame.id < kFirstModuleId) sent.push_back({clock_ms, frame.id, data_of(frame.bytes())});
      }
    }
  }
  void report(uint16_t pressed) {
    panel.reports.push_back(plugged_in ? PanelReport{true, held, pressed} : PanelReport{});
  }
  void set(size_t index, const Data &bytes) {
    TEST_ASSERT_TRUE(module.set(button_pad::setting_button + index, bytes) == Written::Ok);
  }
  void down(size_t index) {
    held |= 1 << index;
    report(1 << index);
  }
  void up(size_t index) {
    held &= ~(1 << index);
    report(0);
  }
  void tap(size_t index) {
    down(index);
    run(1);
    up(index);
  }
  void dsc(uint8_t state) { board.hear(0x19e, {state, 0}); }

  // The first data byte of everything sent with an id.
  Data steps(uint16_t id) const {
    Data found;
    for (const Sent &frame : sent) {
      if (frame.id == id) found.push_back(frame.data[0]);
    }
    return found;
  }
  // Whether the button goes red at any time in the next half second.
  bool shows_refusal(size_t index) {
    bool red = false;
    for (int count = 0; count < 500; ++count) {
      run(1);
      const Colour &colour = panel.picture[index];
      red |= colour.red > 0 && colour.green == 0 && colour.blue == 0;
    }
    return red;
  }
  bool fault(uint8_t bit) {
    Answer answer;
    board.usb.clear();
    for (char character : std::string(">22F100*04CA\n")) module.usb_read(character, clock_ms);
    TEST_ASSERT_EQUAL_STRING("<62F100", board.usb.substr(0, 7).c_str());
    return hex(board.usb.substr(1, 22).c_str())[9] & bit;
  }
};

void a_press_sends_the_stored_messages() {
  Bench bench;
  bench.set(0, kDscOff);
  bench.dsc(0);
  bench.run(1);
  bench.tap(0);
  bench.run(200);
  TEST_ASSERT_EQUAL(2, bench.sent.size());
  const Data off = {0xcf, 0xe7};
  for (const Sent &frame : bench.sent) {
    TEST_ASSERT_EQUAL_HEX16(0x398, frame.id);
    TEST_ASSERT_TRUE(frame.data == off);
  }
  // Measured from when the first had gone, which the pretend board says a tick later.
  TEST_ASSERT_UINT32_WITHIN(1, 21, bench.sent[1].at - bench.sent[0].at);
}

void a_blocked_button_sends_nothing_and_says_so() {
  Bench bench;
  bench.set(0, kDscOff);
  // Nothing heard yet.
  bench.tap(0);
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  // Intervening.
  bench.dsc(3);
  bench.tap(0);
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  // Too short to tell.
  bench.board.hear(0x19e, {});
  bench.tap(0);
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  // Fine once, but not heard since.
  bench.dsc(0);
  bench.run(1001);
  bench.tap(0);
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  TEST_ASSERT_EQUAL(0, bench.sent.size());

  bench.run(200);
  bench.dsc(0);
  bench.tap(0);
  TEST_ASSERT_FALSE(bench.shows_refusal(0));
  TEST_ASSERT_EQUAL(2, bench.sent.size());
}

void becoming_blocked_stops_further_rounds() {
  Bench bench;
  Data off = kDscOff;
  off[6] = 10;
  bench.set(0, off);
  bench.dsc(0);
  bench.tap(0);
  bench.run(30);
  const size_t before = bench.sent.size();
  TEST_ASSERT_TRUE(before > 0 && before < 10);
  bench.dsc(1);
  bench.run(300);
  TEST_ASSERT_EQUAL(before, bench.sent.size());
}

void a_held_button_repeats_and_always_finishes() {
  Bench bench;
  bench.set(3, button(0x6f1, {40, 40}, {.trigger = Trigger::WhileHeld}));
  bench.down(3);
  bench.run(210);
  bench.up(3);
  bench.run(300);
  const Data steps = bench.steps(0x6f1);
  TEST_ASSERT_TRUE(steps.size() >= 6);
  TEST_ASSERT_EQUAL(0, steps.size() % 2);
  TEST_ASSERT_EQUAL(2, steps.back());

  bench.sent.clear();
  bench.tap(3);
  bench.run(300);
  TEST_ASSERT_TRUE(bench.steps(0x6f1) == (Data{1, 2}));
}

void two_buttons_never_mix() {
  Bench bench;
  bench.set(0, button(0x100, {10, 10}, {.repeat = 3}));
  bench.set(1, button(0x200, {10, 10, 10}));
  bench.held = 3;
  bench.report(3);
  bench.run(1);
  bench.held = 0;
  bench.report(0);
  bench.run(300);
  TEST_ASSERT_TRUE(bench.steps(0x100) == (Data{1, 2, 1, 2, 1, 2}));
  TEST_ASSERT_TRUE(bench.steps(0x200) == (Data{1, 2, 3}));
  for (size_t at = 0; at < bench.sent.size(); ++at) {
    TEST_ASSERT_EQUAL_HEX16(at < 6 ? 0x100 : 0x200, bench.sent[at].id);
  }
}

void a_held_button_stands_aside_between_rounds() {
  Bench bench;
  bench.set(0, button(0x100, {20, 20}, {.trigger = Trigger::WhileHeld}));
  bench.set(1, button(0x200, {10}));
  bench.down(0);
  bench.run(50);
  bench.tap(1);
  bench.run(200);
  TEST_ASSERT_TRUE(bench.steps(0x200) == (Data{1}));
  size_t at = 0;
  while (bench.sent[at].id != 0x200) ++at;
  TEST_ASSERT_EQUAL(2, bench.sent[at - 1].data[0]);
  // And then carries on.
  TEST_ASSERT_TRUE(at + 2 < bench.sent.size());
  TEST_ASSERT_EQUAL(1, bench.sent[at + 1].data[0]);
}

void a_press_is_refused_rather_than_sent_late() {
  Bench bench;
  bench.set(0, button(0x100, {250}, {.repeat = 8}));
  bench.set(1, button(0x200, {10}));
  bench.tap(0);
  bench.run(50);
  bench.tap(1);
  bench.run(900);
  TEST_ASSERT_TRUE(bench.shows_refusal(1));
  bench.run(3000);
  TEST_ASSERT_EQUAL(0, bench.steps(0x200).size());
  TEST_ASSERT_EQUAL(8, bench.steps(0x100).size());
}

void a_press_that_cannot_be_sent_shows() {
  for (Access access : {Access::Listen, Access::Modules}) {
    Bench bench(access);
    bench.set(0, button(0x100, {10}));
    bench.tap(0);
    TEST_ASSERT_TRUE(bench.shows_refusal(0));
    TEST_ASSERT_EQUAL(0, bench.sent.size());
  }
  Bench bench;
  bench.set(0, button(0x100, {10}));
  bench.module.set(button_pad::setting_brightness, Data{0});
  bench.board.acknowledged = false;
  bench.tap(0);
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  // Nothing is saved up for when the bus comes back.
  bench.board.acknowledged = true;
  bench.run(1000);
  TEST_ASSERT_EQUAL(0, bench.sent.size());
}

void a_round_is_finished_when_part_of_it_fails() {
  Bench bench;
  bench.set(0, button(0x100, {40, 40, 40}, {.repeat = 5}));
  bench.tap(0);
  bench.run(10);
  bench.board.acknowledged = false;
  bench.run(90);
  bench.board.acknowledged = true;
  TEST_ASSERT_TRUE(bench.shows_refusal(0));
  TEST_ASSERT_TRUE(bench.steps(0x100) == (Data{1, 3}));
}

void nothing_disturbs_a_sequence() {
  Bench bench;
  bench.set(0, button(0x100, {40, 40}));
  bench.tap(0);
  bench.run(5);
  // Changing what it does takes effect next time.
  bench.set(0, button(0x200, {10}));
  TEST_ASSERT_TRUE(bench.pad.busy());
  bench.run(200);
  TEST_ASSERT_TRUE(bench.steps(0x100) == (Data{1, 2}));
  TEST_ASSERT_FALSE(bench.pad.busy());
}

void an_unplugged_pad_lets_go_of_everything() {
  Bench bench;
  TEST_ASSERT_FALSE(bench.fault(button_pad::fault_panel));
  bench.set(0, button(0x100, {20, 20}, {.trigger = Trigger::WhileHeld}));
  bench.down(0);
  bench.run(100);
  bench.plugged_in = false;
  bench.run(100);
  const size_t before = bench.sent.size();
  TEST_ASSERT_EQUAL(0, before % 2);
  bench.run(3000);
  TEST_ASSERT_EQUAL(before, bench.sent.size());
  TEST_ASSERT_TRUE(bench.fault(button_pad::fault_panel));
  bench.held = 0;
  bench.plugged_in = true;
  bench.run(50);
  TEST_ASSERT_FALSE(bench.fault(button_pad::fault_panel));
}

void a_silent_pad_task_lets_go_too() {
  Bench bench;
  bench.set(0, button(0x100, {20, 20}, {.trigger = Trigger::WhileHeld}));
  bench.down(0);
  bench.module.tick(++clock_ms);
  // `run` would report.
  for (int count = 0; count < 400; ++count) bench.module.tick(++clock_ms);
  TEST_ASSERT_FALSE(bench.pad.busy());
}

void a_bouncing_contact_is_one_press() {
  Bench bench;
  bench.set(0, button(0x100, {1}));
  for (int count = 0; count < 2; ++count) {
    bench.tap(0);
    bench.run(5);
  }
  bench.down(0);
  bench.run(500);
  TEST_ASSERT_EQUAL(1, bench.sent.size());
  // As it is let go.
  bench.up(0);
  bench.run(5);
  bench.tap(0);
  bench.run(100);
  TEST_ASSERT_EQUAL(1, bench.sent.size());
  bench.tap(0);
  bench.run(100);
  TEST_ASSERT_EQUAL(2, bench.sent.size());
}

void lights_follow_the_car() {
  Bench bench;
  // Lit while byte 1 of 0x19E, masked with 0x1C, is 4.
  bench.set(0, button(0x100, {10}, {.lit_when = {0x01, 0x9e, 1, 0x1c, 4, 0}}));
  bench.run(30);
  const Colour dim = bench.panel.picture[0];
  TEST_ASSERT_EQUAL(9, dim.red);
  bench.board.hear(0x19e, {0, 0x04});
  bench.run(30);
  const Colour full = {64, 64, 64};
  TEST_ASSERT_TRUE(bench.panel.picture[0] == full);
  // Changing something else forgets nothing.
  bench.module.set(button_pad::setting_brightness, Data{64});
  bench.run(30);
  TEST_ASSERT_TRUE(bench.panel.picture[0] == full);
  bench.run(1000);
  TEST_ASSERT_TRUE(bench.panel.picture[0] == dim);
  TEST_ASSERT_TRUE(bench.panel.picture[1] == Colour{});
}

void nothing_is_brighter_than_the_cap() {
  Bench bench;
  TEST_ASSERT_TRUE(bench.module.set(button_pad::setting_brightness, Data{129}) ==
                   Written::OutOfRange);
  bench.module.set(button_pad::setting_brightness, Data{128});
  for (size_t index = 0; index < 3; ++index) {
    bench.set(index, button(0x100, {10}, {.style = Style(index)}));
  }
  uint8_t highest = 0;
  for (int count = 0; count < 2500; ++count) {
    if (count == 500) bench.tap(0);
    if (count == 1000) bench.board.acknowledged = false;
    if (count == 1200) bench.tap(0);
    bench.run(1);
    for (const Colour &colour : bench.panel.picture) {
      highest = std::max({highest, colour.red, colour.green, colour.blue});
    }
  }
  TEST_ASSERT_EQUAL(128, highest);
}

}  // namespace

void setUp() {}
void tearDown() {}

int main() {
  UNITY_BEGIN();
  RUN_TEST(a_press_sends_the_stored_messages);
  RUN_TEST(a_blocked_button_sends_nothing_and_says_so);
  RUN_TEST(becoming_blocked_stops_further_rounds);
  RUN_TEST(a_held_button_repeats_and_always_finishes);
  RUN_TEST(two_buttons_never_mix);
  RUN_TEST(a_held_button_stands_aside_between_rounds);
  RUN_TEST(a_press_is_refused_rather_than_sent_late);
  RUN_TEST(a_press_that_cannot_be_sent_shows);
  RUN_TEST(a_round_is_finished_when_part_of_it_fails);
  RUN_TEST(nothing_disturbs_a_sequence);
  RUN_TEST(an_unplugged_pad_lets_go_of_everything);
  RUN_TEST(a_silent_pad_task_lets_go_too);
  RUN_TEST(a_bouncing_contact_is_one_press);
  RUN_TEST(lights_follow_the_car);
  RUN_TEST(nothing_is_brighter_than_the_cap);
  return UNITY_END();
}
