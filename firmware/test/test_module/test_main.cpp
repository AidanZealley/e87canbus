// The shared library, through the same bytes as the Rust tests wherever both sides have to agree.
#include <unity.h>

#include "../pretend_board.h"
#include "generated/button-pad.h"
#include "generated/steering.h"

namespace {

struct TestRole : Role {
  bool is_busy = false;
  int changes = 0;
  std::vector<bool> results;
  std::vector<Data> commands;

  bool read(uint16_t id, Answer &out, uint32_t) override {
    if (id != steering::reading_target) return false;
    out.add_u16(799);
    return true;
  }
  void tick(uint32_t) override {}
  void sent(bool ok, uint32_t) override { results.push_back(ok); }
  void command(Bytes data, uint32_t) override { commands.push_back(data_of(data)); }
  void settings_changed() override { ++changes; }
  bool busy() const override { return is_busy; }
};

struct Bench {
  PretendBoard board;
  TestRole role;
  Module module{steering::definition, {0, 1, 0}, board};

  void start() { module.start(role, clock_ms); }
  void run(uint32_t milliseconds) {
    for (uint32_t count = 0; count < milliseconds; ++count) module.tick(++clock_ms);
  }
  Data ask(const Data &request) {
    board.usb.clear();
    char text[600];
    std::string line = ">";
    for (uint8_t byte : request) {
      snprintf(text, sizeof(text), "%02X", byte);
      line += text;
    }
    snprintf(text, sizeof(text), "*%04X\n", crc16(request));
    for (char character : line + text) module.usb_read(character, clock_ms);
    TEST_ASSERT_TRUE(board.usb.size() > 7 && board.usb[0] == '<');
    return hex(board.usb.substr(1, board.usb.size() - 7).c_str());
  }
  void allow(Access access) {
    ask({0x2e, 0x00, 0x01, uint8_t(access)});
    run(2);
  }
};

void expect(const Data &wanted, const Data &found) {
  TEST_ASSERT_EQUAL(wanted.size(), found.size());
  TEST_ASSERT_EQUAL_HEX8_ARRAY(wanted.data(), found.data(), wanted.size());
}

// The same conversation as `answers_are_fixed` in crates/hub/src/simulated/module.rs.
void answers_are_fixed() {
  Bench bench;
  bench.start();
  bench.allow(Access::Modules);
  const std::pair<const char *, const char *> conversation[] = {
      {"22F101", "62F10102"},     {"220100", "62010000"},   {"2E010002", "6E0100"},
      {"220100", "62010002"},     {"228100", "62810000"},   {"2E810002", "7F2E31"},
      {"2E800102", "7F2E31"},      {"228900", "7F2231"},     {"31010202", "71010202"},
      {"220100", "62010000"},
      {"2E010004", "7F2E31"},     {"2E01000101", "7F2E13"}, {"2E090001", "7F2E31"},
      {"2E03000000", "7F2E31"},   {"2E000103", "7F2E31"},   {"2201", "7F2213"},
      {"31010909", "7F3131"},     {"31020201", "7F3131"},   {"1003", "7F1011"},
      {"22F197", "62F1977374656572696E67"},                 {"220301", "620301031F"},
      {"1101", "5101"},
  };
  for (const auto &[question, answer] : conversation) expect(hex(answer), bench.ask(hex(question)));
  bench.run(1);
  TEST_ASSERT_TRUE(bench.board.restarted);
}

// The same line as `messages_share_the_port_with_the_debug_log` in module/usb.rs.
void usb_lines_are_fixed() {
  UsbReader reader;
  bool whole = false;
  for (char character : std::string(">22F197*F794\r\n")) whole |= reader.read(character);
  TEST_ASSERT_TRUE(whole);
  expect({0x22, 0xf1, 0x97}, data_of(reader.request()));

  UsbText text;
  const Data message = {0x22, 0xf1, 0x97};
  const size_t length = usb_response(message, text);
  TEST_ASSERT_EQUAL_STRING("<22F197*F794\n", std::string(text.data(), length).c_str());

  for (const char *bad : {">22F198*F794\n", ">22F19*F794\n", ">*FFFF\n", "22F197*F794\n", ">\n", "\n",
                          ">22F1ZZ*F794\n"}) {
    for (char character : std::string(bad)) TEST_ASSERT_FALSE(reader.read(character));
  }
  for (char character : std::string(2000, '>') + "\n") TEST_ASSERT_FALSE(reader.read(character));
  const uint8_t digits[] = {'1', '2', '3', '4', '5', '6', '7', '8', '9'};
  TEST_ASSERT_EQUAL_HEX16(0x29b1, crc16(digits));
}

void versions_read_as_the_laptop_expects() {
  TEST_ASSERT_EQUAL_STRING("0.1.0", text({0, 1, 0}).data());
  TEST_ASSERT_EQUAL_STRING("9.10.109", text({9, 10, 109}).data());
  TEST_ASSERT_EQUAL_STRING("255.255.255", text({255, 255, 255}).data());
}

// The same bytes as `announcements_round_trip` in module.rs.
void announcements_are_fixed() {
  PretendBoard board;
  TestRole role;
  Module module{button_pad::definition, {0, 3, 12}, board};
  Settings settings(button_pad::definition);
  settings.set_access(Access::Modules);
  Settings::Record record;
  settings.record(record);
  board.flash = data_of(record.bytes());
  module.start(role, clock_ms);
  module.fault(0b10, true);
  const uint8_t brightness[] = {5};
  module.set(button_pad::setting_brightness, brightness);
  // Two hundred seconds later. The bus clears its own fault bit, so use one it does not own.
  module.fault(button_pad::fault_panel, true);
  for (int count = 0; count < 200'000; ++count) module.tick(++clock_ms);
  const auto announced = board.sent_as(0x701);
  TEST_ASSERT_EQUAL(201, announced.size());
  expect({1, 1, 0, 3, 12, 1, 0b10, 0}, [&] {
    Data first = announced[0];
    first[6] = 0b10;  // Sent before the fault was raised.
    return first;
  }());
  expect({1, 1, 0, 3, 12, 0b1101, 1, 200}, announced[200]);
}

void the_counter_is_zero_only_after_a_start() {
  Bench bench;
  bench.start();
  bench.allow(Access::Modules);
  bench.run(300'000);
  int zeros = 0;
  uint8_t before = 0;
  for (const Data &data : bench.board.sent_as(0x702)) {
    zeros += data[7] == 0;
    TEST_ASSERT_EQUAL(before == 255 ? 1 : before + 1, data[7]);
    before = data[7];
  }
  TEST_ASSERT_EQUAL(0, zeros);  // The first was while it was still silent.
}

// The same frames as `the_frames_are_fixed` in module/isotp.rs, answered by the other module.
void long_answers_wait_for_the_laptop() {
  PretendBoard board;
  TestRole role;
  Module module{button_pad::definition, {0, 1, 0}, board};
  Settings settings(button_pad::definition);
  settings.set_access(Access::Modules);
  Settings::Record record;
  settings.record(record);
  board.flash = data_of(record.bytes());
  module.start(role, clock_ms);
  const auto run = [&](int count) {
    while (count--) module.tick(++clock_ms);
  };
  board.hear(0x711, hex("0322F197"));
  run(20);
  TEST_ASSERT_EQUAL(1, board.sent_as(0x721).size());
  expect(hex("100D62F197627574"), board.sent_as(0x721)[0]);
  // The laptop can take half a second to answer.
  run(500);
  board.hear(0x711, hex("300800"));
  run(20);
  TEST_ASSERT_EQUAL(2, board.sent_as(0x721).size());
  expect(hex("21746F6E2D706164"), board.sent_as(0x721)[1]);

  // A second question while an answer is unfinished gets its own answer.
  board.hear(0x711, hex("0322F197"));
  run(20);
  board.hear(0x711, hex("0322F101"));
  run(20);
  expect(hex("0462F10101"), board.sent_as(0x721).back());
}

void a_silent_module_sends_nothing_whatever_it_hears() {
  Bench bench;
  bench.start();
  TEST_ASSERT_EQUAL(Access::Listen, bench.board.access);
  bench.board.hear(0x712, hex("0322F197"));
  bench.board.hear(0x712, hex("1014222222222222"));
  bench.run(3000);
  TEST_ASSERT_FALSE(bench.module.send(Frame(0x398, hex("CFE7")), clock_ms));
  TEST_ASSERT_FALSE(bench.module.send(Frame(0x731, hex("01")), clock_ms));
  TEST_ASSERT_EQUAL(0, bench.board.attempts);
}

void each_level_permits_only_its_own_ids() {
  for (uint32_t id = 0; id <= 0xfff; ++id) {
    const bool own = id == 0x702 || id == 0x722;
    const bool command = id > 0x730 && id <= 0x73f;
    const bool car = id <= 0x7ff && !(id >= 0x700 && id <= 0x73f);
    TEST_ASSERT_FALSE(permits(Access::Listen, 2, id));
    TEST_ASSERT_EQUAL(own || command, permits(Access::Modules, 2, id));
    TEST_ASSERT_EQUAL(own || command || car, permits(Access::Car, 2, id));
  }
}

void going_silent_waits_for_the_answer() {
  Bench bench;
  bench.start();
  bench.allow(Access::Car);
  TEST_ASSERT_EQUAL(Access::Car, bench.board.access);
  bench.board.hear(0x712, hex("042E000100"));
  bench.run(20);
  expect(hex("036E0001"), bench.board.sent_as(0x722).back());
  TEST_ASSERT_EQUAL(Access::Listen, bench.board.access);
  const int attempts = bench.board.attempts;
  bench.run(3000);
  TEST_ASSERT_EQUAL(attempts, bench.board.attempts);
}

void nothing_interrupts_a_busy_module() {
  Bench bench;
  bench.start();
  bench.role.is_busy = true;
  expect(hex("7F2E22"), bench.ask(hex("2E000101")));
  expect(hex("7F3122"), bench.ask(hex("31010201")));
  expect(hex("7F3122"), bench.ask(hex("31010202")));
  expect(hex("7F1122"), bench.ask(hex("1101")));
  bench.run(5);
  TEST_ASSERT_FALSE(bench.board.restarted);
}

void only_saved_settings_survive_a_restart() {
  Bench bench;
  bench.start();
  bench.ask(hex("2E010001"));
  bench.ask(hex("2E000101"));
  expect(hex("71010201"), bench.ask(hex("31010201")));
  bench.ask(hex("2E010003"));
  TEST_ASSERT_TRUE(bench.module.settings().unsaved());

  Bench restarted;
  restarted.board.flash = bench.board.flash;
  restarted.start();
  expect(hex("62010001"), restarted.ask(hex("220100")));
  TEST_ASSERT_EQUAL(Access::Modules, restarted.board.access);
  TEST_ASSERT_FALSE(restarted.module.settings().unsaved());

  restarted.ask(hex("31010203"));
  expect(hex("62010000"), restarted.ask(hex("220100")));
  TEST_ASSERT_EQUAL(Access::Modules, restarted.module.settings().access());
  restarted.ask(hex("31010202"));
  expect(hex("62010001"), restarted.ask(hex("220100")));
}

// The same requests and announcements as `every_real_change_moves_the_revision` in
// crates/hub/src/simulated/module.rs.
void every_real_change_moves_the_revision() {
  Bench bench;
  Settings settings(steering::definition);
  settings.set_access(Access::Modules);
  Settings::Record record;
  settings.record(record);
  bench.board.flash = data_of(record.bytes());
  bench.start();
  const auto expect_state = [&](const Data &request, uint8_t state) {
    bench.ask(request);
    expect({0x62, 0xf1, 0x00, 1, 2, 0, 1, 0, state, 0, 0}, bench.ask(hex("22F100")));
  };
  const Data save = hex("31010201"), revert = hex("31010202"), defaults = hex("31010203");
  expect_state(hex("2E010000"), 0b00000'0'01);
  expect_state(hex("2E010002"), 0b00001'1'01);
  expect_state(hex("2E010002"), 0b00001'1'01);
  expect_state(hex("2E010004"), 0b00001'1'01);
  expect_state(save, 0b00010'0'01);
  expect_state(save, 0b00010'0'01);
  expect_state(defaults, 0b00011'1'01);
  expect_state(revert, 0b00100'0'01);
  expect_state(revert, 0b00100'0'01);
  // Access counts like any other setting.
  expect_state(hex("2E000102"), 0b00101'1'10);
  expect_state(hex("2E000102"), 0b00101'1'10);
  expect(hex("62800101"), bench.ask(hex("228001")));
  expect_state(save, 0b00110'0'10);
  expect(hex("62800102"), bench.ask(hex("228001")));
  for (uint8_t count = 7; count < 32; ++count) {
    expect_state({0x2e, 0x01, 0x00, uint8_t(count % 2)}, count << 3 | 0b1'10);
  }
  expect_state(hex("2E010000"), 0b00000'1'10);

  Bench restarted;
  restarted.board.flash = bench.board.flash;
  restarted.start();
  TEST_ASSERT_EQUAL(0, restarted.module.settings().revision());
}

void damaged_settings_are_never_used() {
  Bench bench;
  bench.start();
  bench.ask(hex("2E010002"));
  bench.ask(hex("2E000102"));
  bench.ask(hex("31010201"));
  const Data good = bench.board.flash;
  const auto check_damaged = [](const Data &flash) {
    Bench damaged;
    damaged.board.flash = flash;
    damaged.start();
    TEST_ASSERT_EQUAL(Access::Listen, damaged.board.access);
    expect(hex("62010000"), damaged.ask(hex("220100")));
    TEST_ASSERT_BITS_HIGH(steering::fault_settings, damaged.ask(hex("22F100"))[9]);
    // Saving again puts it right.
    damaged.ask(hex("31010201"));
    TEST_ASSERT_BITS_LOW(steering::fault_settings, damaged.ask(hex("22F100"))[9]);
  };
  for (size_t at = 0; at < good.size(); ++at) {
    Data flipped = good;
    flipped[at] ^= 0x10;
    check_damaged(flipped);
    if (at > 0) check_damaged(Data(good.begin(), good.begin() + at));
  }
  // Undamaged, but with a value this firmware does not allow.
  Data wrong = good;
  wrong[5] = 9;
  const uint16_t check = crc16(Bytes(wrong).first(wrong.size() - 2));
  wrong[wrong.size() - 2] = check >> 8;
  wrong[wrong.size() - 1] = check & 0xff;
  check_damaged(wrong);
}

void failing_to_save_is_reported() {
  Bench bench;
  bench.start();
  bench.board.flash_works = false;
  bench.ask(hex("2E010002"));
  expect(hex("7F3172"), bench.ask(hex("31010201")));
  TEST_ASSERT_TRUE(bench.module.settings().unsaved());
}

void an_empty_bus_is_not_flooded_and_shows_a_fault() {
  Bench bench;
  bench.start();
  bench.board.acknowledged = false;
  bench.allow(Access::Modules);
  const int before = bench.board.attempts;
  bench.run(10'000);
  const int attempts = bench.board.attempts - before;
  // Ten announcements, each tried for 50 ms at most.
  TEST_ASSERT_GREATER_THAN(10, attempts);
  TEST_ASSERT_LESS_THAN(250, attempts);
  TEST_ASSERT_BITS_HIGH(steering::fault_can, bench.ask(hex("22F100"))[9]);
  bench.board.acknowledged = true;
  bench.run(1100);
  TEST_ASSERT_BITS_LOW(steering::fault_can, bench.ask(hex("22F100"))[9]);
}

void a_frame_that_cannot_be_sent_is_given_up_on_quickly() {
  Bench bench;
  bench.start();
  bench.allow(Access::Car);
  bench.board.acknowledged = false;
  TEST_ASSERT_TRUE(bench.module.send(Frame(0x398, hex("CFE7")), clock_ms));
  TEST_ASSERT_TRUE(bench.module.send(Frame(0x398, hex("CFE3")), clock_ms));
  bench.run(Outbox::kDeadlineMs + 5);
  TEST_ASSERT_EQUAL(2, bench.role.results.size());
  TEST_ASSERT_FALSE(bench.role.results[0] || bench.role.results[1]);
  // Nothing is left to be sent late.
  bench.board.acknowledged = true;
  bench.run(20);
  TEST_ASSERT_EQUAL(0, bench.board.sent_as(0x398).size());
}

void leaving_the_bus_waits_longer_each_time() {
  Bench bench;
  bench.start();
  bench.allow(Access::Modules);
  for (uint32_t wait : {250, 500, 1000, 2000, 4000, 8000, 8000}) {
    bench.board.events.push_back({CanEvent::Type::BusOff});
    const int rejoins = bench.board.rejoins;
    bench.board.attempts = 0;
    bench.run(wait);
    TEST_ASSERT_EQUAL(rejoins, bench.board.rejoins);
    bench.run(2);
    TEST_ASSERT_EQUAL(rejoins + 1, bench.board.rejoins);
    TEST_ASSERT_EQUAL(0, bench.board.attempts);
    TEST_ASSERT_BITS_HIGH(steering::fault_can, bench.ask(hex("22F100"))[9]);
  }
  bench.board.events.push_back({CanEvent::Type::Rejoined});
  bench.run(1100);
  TEST_ASSERT_GREATER_THAN(0, bench.board.attempts);
  TEST_ASSERT_BITS_LOW(steering::fault_can, bench.ask(hex("22F100"))[9]);
}

void commands_reach_the_role() {
  Bench bench;
  bench.start();
  bench.board.hear(0x732, {1, 2});
  bench.board.hear(0x731, {1, 3});
  bench.run(1);
  TEST_ASSERT_EQUAL(1, bench.role.commands.size());
  expect({1, 2}, bench.role.commands[0]);
}

}  // namespace

void setUp() {}
void tearDown() {}

int main() {
  UNITY_BEGIN();
  RUN_TEST(answers_are_fixed);
  RUN_TEST(usb_lines_are_fixed);
  RUN_TEST(versions_read_as_the_laptop_expects);
  RUN_TEST(announcements_are_fixed);
  RUN_TEST(the_counter_is_zero_only_after_a_start);
  RUN_TEST(long_answers_wait_for_the_laptop);
  RUN_TEST(a_silent_module_sends_nothing_whatever_it_hears);
  RUN_TEST(each_level_permits_only_its_own_ids);
  RUN_TEST(going_silent_waits_for_the_answer);
  RUN_TEST(nothing_interrupts_a_busy_module);
  RUN_TEST(only_saved_settings_survive_a_restart);
  RUN_TEST(every_real_change_moves_the_revision);
  RUN_TEST(damaged_settings_are_never_used);
  RUN_TEST(failing_to_save_is_reported);
  RUN_TEST(an_empty_bus_is_not_flooded_and_shows_a_fault);
  RUN_TEST(a_frame_that_cannot_be_sent_is_given_up_on_quickly);
  RUN_TEST(leaving_the_bus_waits_longer_each_time);
  RUN_TEST(commands_reach_the_role);
  return UNITY_END();
}
