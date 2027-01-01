// A steering curve: valve current for each road speed. Defined in crates/core/src/module/curve.rs.
#pragma once

#include <optional>

#include "../../../generated/protocol.h"
#include "bytes.h"

struct Curve {
  struct Point {
    uint16_t decikph;
    uint16_t milliamps;
  };
  Point points[protocol::curve_points];

  // Straight lines between points, flat after the last one.
  float milliamps_at(float kph) const {
    const float speed = kph * 10;
    if (!(speed > 0)) return points[0].milliamps;
    for (size_t index = 1; index < protocol::curve_points; ++index) {
      const Point &low = points[index - 1], &high = points[index];
      if (speed <= high.decikph) {
        const float along = (speed - low.decikph) / (high.decikph - low.decikph);
        return low.milliamps + (float(high.milliamps) - low.milliamps) * along;
      }
    }
    return points[protocol::curve_points - 1].milliamps;
  }
};

// Nothing unless speeds increase from 0 and assistance never does.
inline std::optional<Curve> parse_curve(Bytes bytes) {
  if (bytes.size() != protocol::curve_points * 4) return std::nullopt;
  Curve curve;
  for (size_t index = 0; index < protocol::curve_points; ++index) {
    auto &point = curve.points[index];
    point = {read_u16(bytes, index * 4), read_u16(bytes, index * 4 + 2)};
    const bool in_range =
        point.decikph <= protocol::max_decikph && point.milliamps <= protocol::max_milliamps;
    const bool in_order = index == 0 ? point.decikph == 0
                                     : point.decikph > curve.points[index - 1].decikph &&
                                           point.milliamps <= curve.points[index - 1].milliamps;
    if (!in_range || !in_order) return std::nullopt;
  }
  return curve;
}
