// A module's settings: the ones in use, and the ones that survive a restart.
#pragma once

#include "bytes.h"
#include "button.h"
#include "can.h"
#include "curve.h"

enum class Written : uint8_t { Ok, WrongLength, OutOfRange };

inline Written check(const Setting &setting, Bytes bytes) {
  if (setting.length != 0 && bytes.size() != setting.length) return Written::WrongLength;
  bool valid = false;
  switch (setting.kind) {
    case Kind::Toggle:
      valid = bytes[0] <= 1;
      break;
    case Kind::Unsigned:
    case Kind::Signed: {
      int64_t value = setting.kind == Kind::Signed && bytes[0] & 0x80 ? -1 : 0;
      for (uint8_t byte : bytes) value = value * 256 + byte;
      valid = value >= setting.min && value <= setting.max;
      break;
    }
    case Kind::Choice:
      valid = std::find(setting.options.begin(), setting.options.end(), bytes[0]) !=
              setting.options.end();
      break;
    case Kind::Button:
      valid = parse_button(bytes).has_value();
      break;
    case Kind::SteeringCurve:
      valid = parse_curve(bytes).has_value();
      break;
  }
  return valid ? Written::Ok : Written::OutOfRange;
}

class Settings {
 public:
  // The saved record: a format number, the access level, then id, length and bytes for each
  // value, and a CRC.
  using Record = Message<4 + kMaxValues * (3 + kMaxValueLength)>;
  enum class Loaded : uint8_t { Saved, NothingSaved, Damaged };

  explicit Settings(const Definition &definition) : definition_(definition) { start_afresh(); }

  // Anything wrong anywhere means none of it is trusted, including the access level.
  Loaded load(Bytes record) {
    start_afresh();
    if (record.empty()) return Loaded::NothingSaved;
    if (read(record)) {
      saved_ = in_use_;
      revision_ = 0;
      return Loaded::Saved;
    }
    start_afresh();
    return Loaded::Damaged;
  }

  void record(Record &out) const {
    out.clear();
    out.add(kFormat);
    out.add(uint8_t(in_use_.access));
    for_each([&](const Setting &, uint16_t id, size_t index) {
      const Value &value = in_use_.values[index];
      out.add_u16(id);
      out.add(value.length);
      out.add(value.view());
    });
    out.add_u16(crc16(out.bytes()));
  }

  // Call once `record` is safely stored.
  void mark_saved() { replace(saved_, in_use_); }
  void revert() { replace(in_use_, saved_); }
  // Leaves the access level alone: it is not in the definition file.
  void use_defaults() {
    Values wanted = in_use_;
    for_each([&](const Setting &setting, uint16_t, size_t index) {
      wanted.values[index].set(setting.fallback);
    });
    replace(in_use_, wanted);
  }
  bool unsaved() const { return !(in_use_ == saved_); }
  // Goes up by one, and round to 0, whenever anything in use or saved really changes, access
  // included. Defined in crates/core/src/module.rs.
  uint8_t revision() const { return revision_; }

  Access access() const { return in_use_.access; }
  Access saved_access() const { return saved_.access; }
  void set_access(Access access) {
    Values wanted = in_use_;
    wanted.access = access;
    replace(in_use_, wanted);
  }

  // Empty when there is no such setting. Every setting has at least one byte.
  Bytes get(uint16_t id) const { return find(in_use_, id); }
  Bytes get_saved(uint16_t id) const { return find(saved_, id); }

  Written set(uint16_t id, Bytes bytes) {
    Written result = Written::OutOfRange;
    for_each([&](const Setting &setting, uint16_t it, size_t index) {
      if (it != id) return;
      result = bytes.size() > kMaxValueLength ? Written::WrongLength : check(setting, bytes);
      if (result != Written::Ok || std::ranges::equal(in_use_.values[index].view(), bytes)) return;
      in_use_.values[index].set(bytes);
      count_change();
    });
    return result;
  }

 private:
  static constexpr uint8_t kFormat = 1;

  struct Value {
    uint8_t length = 0;
    uint8_t bytes[kMaxValueLength] = {};

    Bytes view() const { return {bytes, length}; }
    void set(Bytes value) {
      *this = {};
      length = value.size();
      std::copy(value.begin(), value.end(), bytes);
    }
    bool operator==(const Value &) const = default;
  };
  struct Values {
    Access access = Access::Listen;
    Value values[kMaxValues];
    bool operator==(const Values &) const = default;
  };

  template <typename Visit>
  void for_each(Visit visit) const {
    size_t index = 0;
    for (const Setting &setting : definition_.settings) {
      for (uint16_t offset = 0; offset < setting.count; ++offset) {
        visit(setting, uint16_t(setting.id + offset), index++);
      }
    }
  }

  Bytes find(const Values &values, uint16_t id) const {
    Bytes found;
    for_each([&](const Setting &, uint16_t it, size_t index) {
      if (it == id) found = values.values[index].view();
    });
    return found;
  }

  void replace(Values &old, const Values &wanted) {
    if (old == wanted) return;
    old = wanted;
    count_change();
  }
  void count_change() { revision_ = (revision_ + 1) % protocol::revisions; }

  void start_afresh() {
    in_use_ = {};
    use_defaults();
    saved_ = in_use_;
    revision_ = 0;
  }

  // A setting this firmware no longer has is skipped, and a new one keeps its default.
  bool read(Bytes record) {
    if (record.size() < 4 || record[0] != kFormat || record[1] > uint8_t(Access::Car)) return false;
    const Bytes body = record.first(record.size() - 2);
    if (crc16(body) != read_u16(record, body.size())) return false;
    in_use_.access = Access(record[1]);
    for (size_t at = 2; at < body.size();) {
      if (body.size() - at < 3) return false;
      const uint16_t id = read_u16(body, at);
      const size_t length = body[at + 2];
      at += 3;
      if (body.size() - at < length) return false;
      if (!get(id).empty() && set(id, body.subspan(at, length)) != Written::Ok) return false;
      at += length;
    }
    return true;
  }

  const Definition &definition_;
  Values in_use_;
  Values saved_;
  uint8_t revision_ = 0;
};
