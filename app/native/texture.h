#pragma once
#include <cstdint>
#include <string>

// id points to 16 bytes. kind 0 = BGRA, 1 = H264, 2 = HEVC, 3 = AV1.
// The packet and id are borrowed only during Submit.
using Submit = int64_t (*)(const uint8_t*, uint32_t, uint32_t, uint32_t,
                           const uint8_t*, size_t);
using Install = void (*)(Submit);
inline std::string SessionKey(const uint8_t* id) {
  constexpr char digits[] = "0123456789abcdef";
  std::string key(32, '0');
  for (int i = 0; i < 16; ++i) {
    key[i * 2] = digits[id[i] >> 4];
    key[i * 2 + 1] = digits[id[i] & 15];
  }
  return key;
}
