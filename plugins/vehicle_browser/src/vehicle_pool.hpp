#pragma once
#include <vise.h>
#include <cstdint>

namespace workshop::vehicle_pool {
// Image-relative return addresses of the two 1.0.2.1 CVehicleModelInfo queries.
inline constexpr std::uintptr_t allocation = 0x05abbd45;
inline constexpr std::uintptr_t aggregate = 0x05ca7ed1;
inline constexpr std::uint32_t vehicle = 0xcc6d84e1;
inline constexpr std::uint32_t minimum = 512;

constexpr bool matches(std::uintptr_t caller, std::uint32_t key, std::uint32_t fallback) {
    return key == vehicle && ((caller == allocation && fallback == 1) ||
                              (caller == aggregate && fallback == 0));
}

// Missing values use the caller's default (0 or 1). Preserve both, the
// invalid sentinel and larger custom pools.
constexpr std::uint32_t effective(std::uint32_t value) {
    return value > 1 && value < minimum ? minimum : value;
}

void start(const vise_host_api_v1* host) noexcept;
void report(const vise_host_api_v1* host) noexcept;
}
