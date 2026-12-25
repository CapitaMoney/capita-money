// SPDX-License-Identifier: AGPL-3.0-only
// Swift's door to the native network part (src/door.rs, mod c). Lines are
// numbers; one that is wrong or over does nothing.
#ifndef CAPITA_PHONE_NET_H
#define CAPITA_PHONE_NET_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/// Starts a line; `dir`: UTF-8 path of the folder for files. 0: not possible.
uint64_t capita_net_start(const uint8_t *dir, size_t len);
/// Hands over a batch of the page.
void capita_net_heard(uint64_t line, const uint8_t *bytes, size_t len);
/// Waits for the next batch for the page; hand it back to capita_net_free.
/// NULL: the line is over.
uint8_t *capita_net_next(uint64_t line, size_t *len);
/// Takes back what capita_net_next gave.
void capita_net_free(uint8_t *bytes, size_t len);
/// How the phone is connected: Wi-Fi that costs nothing by the byte, power.
void capita_net_state(uint64_t line, bool wifi, bool power);
/// The phone has another network now.
void capita_net_changed(uint64_t line);
/// Ends a line.
void capita_net_stop(uint64_t line);

#endif
