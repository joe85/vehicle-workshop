#include "vehicle_pool.hpp"
#include <vise.hpp>
#include <windows.h>
#include <intrin.h>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <string_view>

namespace workshop::vehicle_pool {
namespace {
using Lookup = uint32_t(const void*, uint32_t, uint32_t, uint32_t);
constexpr uintptr_t lookupRva = 0x050cef40;
constexpr uint8_t lookupStart[] = {
    0x85,0xd2,0x74,0x2a,0x41,0x89,0xd2,0x44,0x89,0xc0,0x31,0xd2,0x41,0xf7,0xf2,0x48
};
// Validate both consumers before changing either. End each signature at
// the return address, including the call to the shared lookup.
constexpr uint8_t allocationCall[] = {
    0x41,0xb8,0xe1,0x84,0x6d,0xcc,0x41,0xb9,0x01,0x00,0x00,0x00,
    0x48,0x8b,0x48,0x08,0x8b,0x50,0x10,0xe8,0xfb,0x31,0x61,0xff
};
constexpr uint8_t aggregateCall[] = {
    0x41,0xb8,0xe1,0x84,0x6d,0xcc,0x45,0x31,0xc9,0x89,0xc7,
    0x49,0x8b,0x4e,0x08,0xe8,0x6f,0x70,0x42,0xff
};

bool beforeStartup(uintptr_t base) noexcept {
    __try {
        return !std::memcmp(reinterpret_cast<const void*>(base + allocation - sizeof allocationCall),
                            allocationCall, sizeof allocationCall)
            && !std::memcmp(reinterpret_cast<const void*>(base + aggregate - sizeof aggregateCall),
                            aggregateCall, sizeof aggregateCall)
            && !*reinterpret_cast<const volatile uintptr_t*>(base + 0x0a4b9c40) // allocated pool
            && !*reinterpret_cast<const volatile uint32_t*>(base + 0x07c21ba0); // combined count
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

// VISE publishes the original before activation and removes the hook before
// plugin shutdown. Never reference the menu session from a game thread.
Lookup* original{};
uintptr_t imageBase{};
std::atomic<uint32_t> allocationValue{}, aggregateValue{};
bool pending{};

uint32_t lookup(const void* buckets, uint32_t count, uint32_t key, uint32_t fallback) {
    const auto caller = reinterpret_cast<uintptr_t>(_ReturnAddress()) - imageBase;
    const auto value = original(buckets, count, key, fallback);
    if (!matches(caller, key, fallback)) return value;
    (caller == allocation ? allocationValue : aggregateValue).store(value, std::memory_order_relaxed);
    return effective(value);
}
}

void start(const vise_host_api_v1* api) noexcept {
    const vise::Host host(api);
    vise_target_image_info_v1 image{};
    if (!host.has_hooks() || host.target_image(&image) != VISE_OK || !image.base_address
        || !image.build.data || std::string_view(image.build.data, image.build.len) != "1.0.2.1"
        || image.coff_timestamp != 0x6af783d4 || image.image_size != 0x0b06d000) {
        host.log(VISE_LOG_WARN, "[workshop-browser] CVehicleModelInfo unchanged (requires VISE hooks and 1.0.2.1)");
        return;
    }
    if (original || !beforeStartup(image.base_address)) {
        host.log(VISE_LOG_WARN, "[workshop-browser] CVehicleModelInfo unchanged (late load or unexpected game code)");
        return;
    }
    imageBase = image.base_address;
    vise_handle_t handle{};
    const auto status = host.register_hook(lookupRva, &lookup, &original, &handle, lookupStart);
    if (status != VISE_OK) {
        char message[128];
        std::snprintf(message, sizeof message, "[workshop-browser] CVehicleModelInfo unchanged (VISE hook status %d)", int(status));
        host.log(VISE_LOG_WARN, message);
        return;
    }
    pending = true;
    // Stable capability token read without loading the DLL by shared/vehicle_limit.rs.
    host.log(VISE_LOG_INFO, "[workshop-browser] CVehicleModelInfo startup armed WORKSHOP_POOL_512_V1");
}

void report(const vise_host_api_v1* api) noexcept {
    if (!pending) return;
    pending = false;
    const auto a = allocationValue.load(std::memory_order_relaxed);
    const auto b = aggregateValue.load(std::memory_order_relaxed);
    const bool confirmed = a == b && a > 1 && a != UINT32_MAX;
    char message[192];
    std::snprintf(message, sizeof message,
        "[workshop-browser] CVehicleModelInfo %s allocation=%u->%u aggregate=%u->%u",
        confirmed ? "observed" : "NOT confirmed", a, effective(a), b, effective(b));
    vise::Host(api).log(confirmed ? VISE_LOG_INFO : VISE_LOG_WARN, message);
}
}
