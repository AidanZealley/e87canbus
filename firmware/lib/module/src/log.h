#pragma once

// One line of the debug log, sent over USB beside the requests. Do not start it with `>` or `<`
// or end it with a new line. Lines are dropped rather than ever making the module wait.
void log_line(const char *format, ...) __attribute__((format(printf, 1, 2)));
