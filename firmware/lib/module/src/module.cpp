#include "module.h"

namespace {
constexpr uint32_t kAnnounceMs = 1000;
constexpr uint8_t kOk = 0;

// Also bounds what the hub's controller has to hold. See crates/core/src/module/isotp.rs.
static_assert(ISO_TP_DEFAULT_BLOCK_SIZE == protocol::block_size);
}  // namespace

extern "C" int isotp_user_send_can(uint32_t id, const uint8_t *data, uint8_t size, void *module) {
  auto &self = *static_cast<Module *>(module);
  return self.transmit(Frame(id, {data, size}), Sender::Protocol, self.now()) ? ISOTP_RET_OK
                                                                              : ISOTP_RET_NOSPACE;
}

extern "C" void isotp_user_debug(const char *message, ...) { log_line("isotp: %s", message); }

void Module::start(Role &role, uint32_t now) {
  role_ = &role;
  now_ = now;
  isotp_init_link(&link_, protocol::response_base + definition_.node, link_sending_,
                  sizeof(link_sending_), link_receiving_, sizeof(link_receiving_));
  link_.user_send_can_arg = this;

  static uint8_t record[Settings::Record::capacity()];
  const size_t length = board_.load(record);
  const Settings::Loaded loaded = settings_.load({record, length});
  fault(definition_.settings_fault, loaded == Settings::Loaded::Damaged);
  constexpr const char *kLoaded[] = {"saved settings", "nothing saved, so defaults",
                                     "DAMAGED settings, so defaults"};
  log_line("%s %u.%u.%u starting with %s, access %u", definition_.key, version_.major,
           version_.minor, version_.patch, kLoaded[size_t(loaded)], unsigned(settings_.access()));

  open_can();
  role_->settings_changed();
  announced_at_ = now;
  announce();
}

void Module::tick(uint32_t now) {
  now_ = now;
  // Bounded, so a flood of frames cannot stop everything else.
  CanEvent event;
  for (int count = 0; count < 32 && board_.next(event); ++count) {
    switch (event.type) {
      case CanEvent::Type::Heard:
        hear(event.frame);
        break;
      case CanEvent::Type::Sent:
      case CanEvent::Type::NotSent:
        attempted(event.type == CanEvent::Type::Sent);
        break;
      case CanEvent::Type::BusOff:
        log_line("CAN: left the bus after too many errors");
        health_.bus_off(now);
        break;
      case CanEvent::Type::Rejoined:
        log_line("CAN: back on the bus");
        health_.rejoined();
        break;
    }
  }

  if (since(announced_at_, now) >= kAnnounceMs) {
    announced_at_ += kAnnounceMs;
    // 0 is kept for the first one, so a restart can always be seen.
    counter_ = counter_ == 255 ? 1 : counter_ + 1;
    announce();
  }
  role_->tick(now);
  isotp_poll(&link_);

  while (const auto result = outbox_.expire(now)) report(*result);
  if (health_.on()) {
    if (const Frame *frame = outbox_.next(now)) board_.transmit(*frame);
  } else if (health_.should_rejoin(now)) {
    board_.rejoin_bus();
  }
  fault(definition_.can_fault, health_.fault());
  settle();
}

// Does what has to wait until the last answer has been sent.
void Module::settle() {
  if (!outbox_.empty() || link_.send_status == ISOTP_SEND_STATUS_INPROGRESS) return;
  if (restarting_) board_.restart();
  if (open_as_ != settings_.access()) {
    log_line("CAN: access is now %u", unsigned(settings_.access()));
    open_can();
  }
}

void Module::open_can() {
  open_as_ = settings_.access();
  health_.reset();
  board_.open_can(open_as_);
}

bool Module::transmit(const Frame &frame, Sender sender, uint32_t now) {
  return permits(open_as_, definition_.node, frame.id) && outbox_.push(frame, sender, now);
}

bool Module::send(const Frame &frame, uint32_t now) { return transmit(frame, Sender::Role, now); }

void Module::attempted(bool sent) {
  if (const auto result = outbox_.attempted(sent, now_)) report(*result);
}

void Module::report(const Outbox::Result &result) {
  health_.sent(result.sent);
  if (result.sender == Sender::Role) role_->sent(result.sent, now_);
}

void Module::hear(const Frame &frame) {
  if (frame.id == protocol::command_base + definition_.node) {
    role_->command(frame.bytes(), now_);
  } else if (frame.id == protocol::request_base + definition_.node) {
    // A silent module could not answer, and must not even say "go on".
    if (open_as_ == Access::Listen) return;
    isotp_on_can_message(&link_, frame.data, frame.length);
    uint8_t request[protocol::max_message];
    uint32_t length = 0;
    if (isotp_receive(&link_, request, sizeof(request), &length) != ISOTP_RET_OK) return;
    Answer out;
    answer({request, length}, out);
    // The laptop has given up on any earlier answer, or it would not be asking again.
    link_.send_status = ISOTP_SEND_STATUS_IDLE;
    isotp_send(&link_, out.bytes().data(), out.bytes().size());
  } else {
    role_->heard(frame, now_);
  }
}

void Module::usb_read(char character, uint32_t now) {
  now_ = now;
  if (!usb_.read(character)) return;
  Answer out;
  answer(usb_.request(), out);
  static UsbText text;
  board_.usb_write(text.data(), usb_response(out.bytes(), text));
}

Written Module::set(uint16_t id, Bytes value) {
  const Written written = settings_.set(id, value);
  if (written == Written::Ok) role_->settings_changed();
  return written;
}

// The Rust side's tests in crates/hub/src/simulated/module.rs expect the same answers.
void Module::answer(Bytes request, Answer &out) {
  const uint8_t service = request[0];
  const size_t length = request.size();
  uint8_t refusal = protocol::unsupported;
  switch (service) {
    case 0x22:
      if (length != 3) {
        refusal = protocol::wrong_length;
        break;
      }
      out.add(0x62);
      out.add(request.subspan(1));
      refusal = read(read_u16(request, 1), out);
      break;
    case 0x2e:
      if (length < 4) {
        refusal = protocol::wrong_length;
        break;
      }
      out.add(0x6e);
      out.add(request.subspan(1, 2));
      refusal = write(read_u16(request, 1), request.subspan(3));
      break;
    case 0x31:
      if (length != 4) {
        refusal = protocol::wrong_length;
        break;
      }
      out.add(0x71);
      out.add(request.subspan(1));
      refusal = request[1] == 1 ? run(read_u16(request, 2)) : protocol::out_of_range;
      break;
    case 0x11:
      if (length != 2 || request[1] != 1) {
        refusal = protocol::wrong_length;
        break;
      }
      out.add(0x51);
      out.add(1);
      refusal = role_->busy() ? protocol::wrong_conditions : kOk;
      restarting_ = refusal == kOk;
      break;
  }
  if (refusal == kOk) return;
  out.clear();
  out.add(0x7f);
  out.add(service);
  out.add(refusal);
}

uint8_t Module::read(uint16_t id, Answer &out) {
  switch (id) {
    case protocol::identity_id:
      announcement(out);
      return kOk;
    case protocol::module_key_id:
      for (const char *at = definition_.key; *at; ++at) out.add(*at);
      return kOk;
    case protocol::serial_number_id:
      out.add(board_.serial_number());
      return kOk;
    case protocol::node_id:
      out.add(definition_.node);
      return kOk;
    case protocol::access_id:
      out.add(uint8_t(settings_.access()));
      return kOk;
    case protocol::saved + protocol::access_id:
      out.add(uint8_t(settings_.saved_access()));
      return kOk;
  }
  if (const Bytes value = settings_.get(id); !value.empty()) {
    out.add(value);
    return kOk;
  }
  if (const Bytes value = settings_.get_saved(id - protocol::saved);
      id >= protocol::saved && !value.empty()) {
    out.add(value);
    return kOk;
  }
  return role_->read(id, out, now_) ? kOk : protocol::out_of_range;
}

uint8_t Module::write(uint16_t id, Bytes value) {
  if (id == protocol::access_id) {
    if (value.size() != 1) return protocol::wrong_length;
    if (value[0] > uint8_t(Access::Car)) return protocol::out_of_range;
    if (role_->busy()) return protocol::wrong_conditions;
    settings_.set_access(Access(value[0]));
    return kOk;
  }
  switch (set(id, value)) {
    case Written::Ok:
      return kOk;
    case Written::WrongLength:
      return protocol::wrong_length;
    case Written::OutOfRange:
      break;
  }
  return protocol::out_of_range;
}

uint8_t Module::run(uint16_t routine) {
  switch (routine) {
    case protocol::save: {
      // Writing flash stops both processors for a moment.
      if (role_->busy()) return protocol::wrong_conditions;
      static Settings::Record record;
      settings_.record(record);
      if (!board_.save(record.bytes())) return protocol::storage_failed;
      settings_.mark_saved();
      fault(definition_.settings_fault, false);
      log_line("settings saved");
      return kOk;
    }
    case protocol::revert:
      // May change the access level too.
      if (role_->busy()) return protocol::wrong_conditions;
      settings_.revert();
      break;
    case protocol::defaults:
      settings_.use_defaults();
      break;
    default:
      return protocol::out_of_range;
  }
  role_->settings_changed();
  return kOk;
}

// Defined in crates/core/src/module.rs.
void Module::announcement(Answer &out) const {
  out.add(protocol::version);
  out.add(definition_.type);
  out.add(version_.major);
  out.add(version_.minor);
  out.add(version_.patch);
  out.add(uint8_t(settings_.access()) | settings_.unsaved() << 2 | settings_.revision() << 3);
  out.add(faults_);
  out.add(counter_);
}

void Module::announce() {
  Answer out;
  announcement(out);
  // Not sent at all while silent.
  transmit(Frame(protocol::announce_base + definition_.node, out.bytes()), Sender::Protocol, now_);
}
