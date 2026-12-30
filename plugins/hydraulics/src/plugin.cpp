// Vehicle Workshop hydraulics subplugin: the Luau controller sends the held
// attitude here; we articulate the four CSuspension units instead of rotating
// the entity, so the chassis pitches while the wheels stay in the solver.
// Addresses, field offsets and prologue signatures are the ones verified for
// GTA VI 1.0.2.1 (VIStancer and the VISE stance backend).
#include <vise.h>
#include <vise_game.hpp>
#include <windows.h>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>

namespace {
using namespace vise::natives;

constexpr uintptr_t kRvaVehResolve = 0x00D35050u;
constexpr uintptr_t kRvaVehC32Get = 0x0515D910u;
constexpr uintptr_t kRvaVehWheelGet = 0x0552ACC0u;
constexpr uintptr_t kRvaWheelHeightSet = 0x024F1DD0u;
constexpr uintptr_t kRvaWheelVisualH = 0x053D5CF0u;
constexpr uintptr_t kRvaWheelMgrUpdate = 0x005ED160u;

// LF, RF, LR, RR (eHierarchyId 30-33 on 4-wheel vehicles).
constexpr std::array<uint32_t, 4> kWheelIds = {30u, 31u, 32u, 33u};

// 1964 Impala: ~2.90 m wheelbase, ~1.54 m track. Lifting one axle pivots the
// body about the opposite axle, so the lever is the full distance.
constexpr float kWheelbase = 2.90f;
constexpr float kTrack = 1.54f;
constexpr float kMaxLift = 0.18f;    // equals the rig's 0.18 m droop: wheels stay down
constexpr float kMaxSlam = -0.16f;   // lower limit of the rig
constexpr float kSlamDrop = -0.12f;  // double-tap L3 ride height
constexpr float kTargetEps = 0.004f; // target moved: write physics + visual
constexpr float kDriftEps = 0.02f;   // engine drifted: re-write physics only
constexpr float kMaxAngle = 0.6f;    // rad, ~34 deg

constexpr DWORD kReadMask = PAGE_READONLY | PAGE_READWRITE | PAGE_WRITECOPY |
                            PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
constexpr DWORD kWriteMask =
    PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
constexpr DWORD kExecMask =
    PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;

bool in_region(uintptr_t addr, size_t bytes, DWORD mask) {
    if (addr < 0x10000u || bytes == 0u || addr > 0x00007FFFFFFEFFFFull - bytes) return false;
    struct Entry {
        uintptr_t base;
        uintptr_t end;
        DWORD protect;
    };
    thread_local std::array<Entry, 8> cache{};
    thread_local size_t count = 0u;
    thread_local size_t next = 0u;
    const uintptr_t end_addr = addr + bytes;
    for (size_t i = 0u; i < count; ++i) {
        if (addr >= cache[i].base && end_addr <= cache[i].end) {
            return (cache[i].protect & mask) != 0u;
        }
    }
    MEMORY_BASIC_INFORMATION mbi{};
    if (!VirtualQuery(reinterpret_cast<const void*>(addr), &mbi, sizeof(mbi))) return false;
    if (mbi.State != MEM_COMMIT || (mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS)) != 0u) return false;
    const uintptr_t base = reinterpret_cast<uintptr_t>(mbi.BaseAddress);
    const uintptr_t end = base + mbi.RegionSize;
    if (end_addr > end) return false;
    const size_t slot = (count < cache.size()) ? count++ : (next++ % cache.size());
    cache[slot] = Entry{base, end, mbi.Protect};
    return (mbi.Protect & mask) != 0u;
}

template <typename T>
bool read_mem(uintptr_t addr, T& out) {
    if (!in_region(addr, sizeof(T), kReadMask)) return false;
    __try {
        std::memcpy(&out, reinterpret_cast<const void*>(addr), sizeof(T));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

template <typename T>
bool write_mem(uintptr_t addr, const T& val) {
    if (!in_region(addr, sizeof(T), kWriteMask)) return false;
    __try {
        std::memcpy(reinterpret_cast<void*>(addr), &val, sizeof(T));
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool entry_matches(uintptr_t base, uintptr_t rva, const uint8_t* expected, size_t len) {
    if (len == 0u || len > 32u || rva >= 0x0B06D000u) return false;
    if (!in_region(base + rva, len, kExecMask) || !in_region(base + rva, len, kReadMask)) {
        return false;
    }
    uint8_t actual[32]{};
    __try {
        std::memcpy(actual, reinterpret_cast<const void*>(base + rva), len);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
    return std::memcmp(actual, expected, len) == 0;
}

bool verify_prologues(uintptr_t base) {
    static constexpr uint8_t kResolve[] = {0x56, 0x48, 0x83, 0xEC, 0x20, 0xE8,
                                           0x76, 0x22, 0x70, 0xFF, 0x48, 0x85};
    static constexpr uint8_t kC32[] = {0x89, 0xC8, 0x25, 0x00, 0x00, 0x3E,
                                       0x00, 0x3D, 0x00, 0x00, 0x04, 0x00};
    static constexpr uint8_t kWheel[] = {0x41, 0x89, 0xD0, 0x41, 0x8D, 0x40,
                                         0xE2, 0x83, 0xF8, 0x15, 0x77, 0x21};
    static constexpr uint8_t kHeight[] = {0xC5, 0xFA, 0x11, 0x49, 0x48,
                                          0xE9, 0xE6, 0xFC, 0xD1, 0x02};
    static constexpr uint8_t kVisual[] = {0x56, 0x48, 0x83, 0xEC, 0x40, 0xC5, 0xF8, 0x29,
                                          0x7C, 0x24, 0x30, 0xC5, 0xF8, 0x29, 0x74, 0x24};
    static constexpr uint8_t kBounds[] = {0x83, 0x79, 0x64, 0x00, 0x0F, 0x8E, 0x76, 0x54};
    return entry_matches(base, kRvaVehResolve, kResolve, sizeof(kResolve)) &&
           entry_matches(base, kRvaVehC32Get, kC32, sizeof(kC32)) &&
           entry_matches(base, kRvaVehWheelGet, kWheel, sizeof(kWheel)) &&
           entry_matches(base, kRvaWheelHeightSet, kHeight, sizeof(kHeight)) &&
           entry_matches(base, kRvaWheelVisualH, kVisual, sizeof(kVisual)) &&
           entry_matches(base, kRvaWheelMgrUpdate, kBounds, sizeof(kBounds));
}

struct Wheel {
    uintptr_t wheel = 0u;
    uintptr_t runtime = 0u;
    float stock = 0.0f;        // untouched +0x48
    float last = 0.0f;         // last height we asked for
    float target = 0.0f;       // last applied offset
    float extra = 0.0f;        // untouched +0x38 extra lower travel
    float extra_written = 0.0f;
    unsigned hold = 0u;        // ticks to wait before the next drift re-enforcement
};

struct Binding {
    vise::NativeHandle handle{};
    uintptr_t vehicle = 0u;
    uintptr_t c32 = 0u;
    uint64_t model = 0u;
    std::array<Wheel, 4> wheels{};
    bool valid = false;
};

bool same_wheels(const Binding& a, const Binding& b) {
    for (size_t i = 0u; i < 4u; ++i) {
        if (a.wheels[i].wheel != b.wheels[i].wheel ||
            a.wheels[i].runtime != b.wheels[i].runtime) {
            return false;
        }
    }
    return true;
}

uintptr_t resolve_vehicle(uintptr_t base, vise::NativeHandle handle) {
    __try {
        alignas(16) vise::NativeHandle copy = handle;
        const auto resolve_veh =
            reinterpret_cast<uintptr_t (*)(const vise::NativeHandle*)>(base + kRvaVehResolve);
        return resolve_veh(&copy);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0u;
    }
}

// Resolve the player's vehicle into its wheels and capture the untouched
// heights before the first write. Refuses when the game's native lowered
// mode owns the suspension.
bool resolve(uintptr_t base, vise::NativeHandle handle, Binding& out) {
    out = {};
    __try {
        alignas(16) vise::NativeHandle copy = handle;
        const auto resolve_veh =
            reinterpret_cast<uintptr_t (*)(const vise::NativeHandle*)>(base + kRvaVehResolve);
        const auto get_c32 = reinterpret_cast<uintptr_t (*)(uint32_t)>(base + kRvaVehC32Get);
        const auto get_wheel =
            reinterpret_cast<uintptr_t (*)(void*, uint32_t)>(base + kRvaVehWheelGet);

        const uintptr_t vehicle = resolve_veh(&copy);
        if (vehicle == 0u) return false;
        uintptr_t model_info = 0u;
        uint64_t model = 0u;
        uint32_t ecs = 0u;
        if (!read_mem(vehicle + 0x20u, model_info) || model_info == 0u ||
            !read_mem(model_info + 0x60u, model) || model == 0u ||
            !read_mem(vehicle + 0x9Cu, ecs) || ecs == 0u) {
            return false;
        }
        const uintptr_t c32 = get_c32(ecs);
        if (c32 == 0u) return false;
        uint32_t count = 0u;
        uint32_t flags = 0u;
        if (!read_mem(c32 + 0x94u, count) || count != 4u || !read_mem(c32 + 0x10u, flags)) {
            return false;
        }
        if ((flags & 1u) != 0u) return false; // native lowered mode owns the rig

        for (size_t i = 0u; i < 4u; ++i) {
            const uintptr_t wheel = get_wheel(reinterpret_cast<void*>(c32), kWheelIds[i]);
            if (wheel == 0u) return false;
            uintptr_t owner = 0u;
            uintptr_t runtime = 0u;
            float stock = 0.0f;
            float extra = 0.0f;
            if (!read_mem(wheel + 0x1160u, owner) || owner != vehicle) return false;
            if (!read_mem(wheel + 0x1180u, runtime) || runtime == 0u) return false;
            if (!read_mem(runtime + 0x48u, stock) || !std::isfinite(stock) ||
                std::fabs(stock) > 1.0f) {
                return false;
            }
            if (!read_mem(runtime + 0x38u, extra) || !std::isfinite(extra)) return false;
            for (size_t j = 0u; j < i; ++j) {
                if (out.wheels[j].wheel == wheel || out.wheels[j].runtime == runtime) return false;
            }
            auto& slot = out.wheels[i];
            slot.wheel = wheel;
            slot.runtime = runtime;
            slot.stock = stock;
            slot.last = stock;
            slot.target = 0.0f;
            slot.extra = extra;
            slot.extra_written = extra;
            slot.hold = 0u;
        }
        out.handle = handle;
        out.vehicle = vehicle;
        out.c32 = c32;
        out.model = model;
        out.valid = true;
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        out = {};
        return false;
    }
}

bool set_physics(uintptr_t base, const Wheel& wheel, float height) {
    if (!std::isfinite(height) || std::fabs(height) > 1.0f) return false;
    __try {
        const auto set_runtime =
            reinterpret_cast<void (*)(uintptr_t, float)>(base + kRvaWheelHeightSet);
        set_runtime(wheel.runtime, height);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool set_visual(uintptr_t base, const Wheel& wheel, float height) {
    uintptr_t info = 0u;
    float authored = 0.0f;
    float secondary = 0.0f;
    if (!read_mem(wheel.runtime + 0x08u, info) || info == 0u) return false;
    if (!read_mem(info + 0x9Cu, authored) || !std::isfinite(authored)) return false;
    if (!read_mem(wheel.runtime + 0x4Cu, secondary) || !std::isfinite(secondary)) return false;
    const float visual = authored + height + secondary;
    if (!std::isfinite(visual)) return false;
    __try {
        const auto set_wheel_visual =
            reinterpret_cast<void (*)(uintptr_t, float)>(base + kRvaWheelVisualH);
        set_wheel_visual(wheel.wheel + 0xC00u, visual);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

bool set_height(uintptr_t base, const Wheel& wheel, float height) {
    const bool physics = set_physics(base, wheel, height);
    const bool visual = set_visual(base, wheel, height);
    return physics && visual;
}

bool update_bounds(uintptr_t base, uintptr_t wheel_mgr) {
    if (wheel_mgr == 0u) return false;
    __try {
        const auto update = reinterpret_cast<void (*)(void*, void*)>(base + kRvaWheelMgrUpdate);
        update(reinterpret_cast<void*>(wheel_mgr), nullptr);
        return true;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return false;
    }
}

struct State {
    std::atomic<bool> active{false};
    std::atomic<bool> slam{false};
    std::atomic<float> pitch{0.0f}; // rad, + = nose up
    std::atomic<float> roll{0.0f};  // rad, + = right side up
    std::atomic<unsigned> sequence{0};
};

constexpr char kEvent[] = "workshop:hydraulics";
constexpr char kReady[] = "workshop:hydraulics:ready";

bool read_number(std::string_view json, const char* key, float& out) {
    const std::string needle = std::string("\"") + key + "\":";
    const auto at = json.find(needle);
    if (at == std::string_view::npos) return false;
    const char* begin = json.data() + at + needle.size();
    char* end = nullptr;
    const float value = std::strtof(begin, &end);
    if (end == begin || !std::isfinite(value)) return false;
    out = value;
    return true;
}

bool read_bool(std::string_view json, const char* key, bool& out) {
    const std::string needle = std::string("\"") + key + "\"";
    auto at = json.find(needle);
    if (at == std::string_view::npos) return false;
    at = json.find(':', at + needle.size());
    if (at == std::string_view::npos) return false;
    ++at;
    while (at < json.size() && (json[at] == ' ' || json[at] == '\t')) ++at;
    if (json.substr(at, 4) == "true") {
        out = true;
        return true;
    }
    if (json.substr(at, 5) == "false") {
        out = false;
        return true;
    }
    return false;
}

void on_event(void* user, vise_str_view_t, vise_str_view_t payload) noexcept {
    auto* state = static_cast<State*>(user);
    if (!state) return;
    try {
        const std::string_view json(payload.data ? payload.data : "", payload.len);
        bool active = false;
        if (read_bool(json, "active", active)) state->active.store(active);
        bool slam = false;
        if (read_bool(json, "slam", slam)) state->slam.store(slam);
        float value = 0.0f;
        if (read_number(json, "pitch", value)) state->pitch.store(value);
        if (read_number(json, "roll", value)) state->roll.store(value);
        state->sequence.fetch_add(1u, std::memory_order_relaxed);
    } catch (...) {
    }
}

float clampf(float v, float lo, float hi) {
    if (!std::isfinite(v)) return 0.0f;
    return v < lo ? lo : (v > hi ? hi : v);
}

// Raising one corner pivots the body about the opposite axle/side, so only
// the requested side is lifted and the opposite stays at stock ride height.
// +pitch = nose up; +roll = right side up. SET_ENTITY_ROTATION uses the
// opposite roll convention, so the jump negates roll to lift the same side.
constexpr float axis_lift(float value, bool positive_side) {
    return positive_side ? (value > 0.0f ? value : 0.0f) : (value < 0.0f ? -value : 0.0f);
}
constexpr float wheel_lift(bool front, bool left, float pitch, float roll) {
    return axis_lift(pitch, front) + axis_lift(roll, !left);
}
static_assert(wheel_lift(true, false, 1.0f, 0.0f) == 1.0f);  // nose up lifts the front
static_assert(wheel_lift(false, true, 1.0f, 0.0f) == 0.0f);  // ...and leaves the rear
static_assert(wheel_lift(false, true, -1.0f, 0.0f) == 1.0f); // rear up
static_assert(wheel_lift(true, false, 0.0f, 1.0f) == 1.0f);  // stick right lifts the right
static_assert(wheel_lift(true, true, 0.0f, 1.0f) == 0.0f);   // ...left stays
static_assert(wheel_lift(true, true, 0.0f, -1.0f) == 1.0f);  // stick left lifts the left
static_assert(wheel_lift(true, false, 1.0f, 1.0f) == 2.0f);  // diagonals add

struct Session {
    const vise_host_api_v1* host{};
    vise::game::NativeInvoker inv;
    State state;
    Binding binding{};
    std::array<float, 4> applied{};
    uintptr_t base = 0u;
    bool checked = false;
    bool supported = false;
    vise_handle_t tick{};
    vise_handle_t event{};
    unsigned ready{};
    unsigned last_sequence = 0u;
    unsigned quiet = 0u;
    unsigned log_tick = 0u;
};

// Restore only after re-resolving the stored handle and only when the live
// height is still ours; a value written by someone else is left alone.
void restore(Session& s) {
    if (!s.binding.valid) return;
    const Binding old = s.binding;

    const uintptr_t vehicle = resolve_vehicle(s.base, old.handle);
    if (vehicle == 0u || vehicle != old.vehicle) {
        s.binding = {};
        s.applied = {};
        return;
    }

    Binding check{};
    if (resolve(s.base, old.handle, check) &&
        (check.c32 != old.c32 || check.model != old.model || !same_wheels(check, old))) {
        // The rig was rebuilt: the captured wheel pointers are stale, never write through them.
        s.binding = {};
        s.applied = {};
        return;
    }

    bool wrote = false;
    bool ok = true;
    for (const auto& wheel : old.wheels) {
        uintptr_t owner = 0u;
        if (!read_mem(wheel.wheel + 0x1160u, owner) || owner != old.vehicle) {
            ok = false;
            continue;
        }
        float live = 0.0f;
        if (!read_mem(wheel.runtime + 0x48u, live) || !std::isfinite(live)) {
            ok = false;
            continue;
        }
        const bool ours = live >= std::min(wheel.stock, wheel.last) - 0.003f &&
                          live <= std::max(wheel.stock, wheel.last) + 0.003f;
        if (!ours) continue;
        if (std::fabs(live - wheel.stock) <= kTargetEps) continue;
        if (set_height(s.base, wheel, wheel.stock)) {
            wrote = true;
        } else {
            ok = false;
        }
    }
    if (wrote) update_bounds(s.base, old.c32);
    if (ok) {
        s.binding = {};
        s.applied = {};
    }
}

void init(Session& s) {
    s.checked = true;
    if (!s.host) return;
    vise_target_image_info_v1 image{};
    image.size = sizeof(image);
    if (vise::Host(s.host).target_image(&image) == VISE_OK && image.base_address != 0u) {
        s.base = static_cast<uintptr_t>(image.base_address);
    }
    s.supported = s.base != 0u && verify_prologues(s.base);
    vise::Host(s.host).log(s.supported ? VISE_LOG_INFO : VISE_LOG_WARN,
                           s.supported ? "[workshop-hydraulics] 1.0.2.1 suspension backend ready"
                                       : "[workshop-hydraulics] 1.0.2.1 suspension backend unavailable");
}

void log_state(Session& s, const char* why) {
    char line[256];
    std::snprintf(line, sizeof(line),
                  "[workshop-hydraulics] %s model=%016llx off=%.3f,%.3f,%.3f,%.3f "
                  "live=%.3f,%.3f,%.3f,%.3f",
                  why, static_cast<unsigned long long>(s.binding.model), s.applied[0],
                  s.applied[1], s.applied[2], s.applied[3], s.binding.wheels[0].last,
                  s.binding.wheels[1].last, s.binding.wheels[2].last, s.binding.wheels[3].last);
    vise::Host(s.host).log(VISE_LOG_INFO, line);
}

void on_tick(void* user, double dt) noexcept {
    auto* s = static_cast<Session*>(user);
    if (!s) return;
    try {
        if (!s->checked) init(*s);
        if (!s->supported) return;
        if ((++s->ready % 120u) == 0u && s->host->emit_event) {
            s->host->emit_event(s->host->ctx, vise::view(kReady), vise::view("{}"), 0u);
        }

        // The controller emits one event per tick while held. If it stops
        // (script reload, error), drop the hold instead of freezing the car raised.
        const unsigned sequence = s->state.sequence.load(std::memory_order_relaxed);
        if (sequence != s->last_sequence) {
            s->last_sequence = sequence;
            s->quiet = 0u;
        } else if (!s->state.active.load()) {
            s->quiet = 0u;
        } else if (++s->quiet > 30u) {
            s->state.active.store(false);
        }

        if (!s->state.active.load()) {
            restore(*s);
            return;
        }

        const auto ped = s->inv.call<vise::NativeHandle>(PLAYER::GET_PLAYER_PED, 0);
        if (!ped.valid()) {
            restore(*s);
            return;
        }
        const auto car = s->inv.call<vise::NativeHandle>(PED::GET_VEHICLE_PED_IS_USING, ped, false);
        if (!car.valid()) {
            restore(*s);
            return;
        }
        const auto driver = s->inv.call<vise::NativeHandle>(VEHICLE::GET_PED_IN_VEHICLE_SEAT, car, -1);
        if (!(driver == ped)) {
            restore(*s);
            return;
        }

        Binding observed{};
        if (!resolve(s->base, car, observed)) {
            restore(*s);
            return;
        }
        if (!s->binding.valid || s->binding.vehicle != observed.vehicle ||
            s->binding.c32 != observed.c32 || s->binding.model != observed.model) {
            restore(*s);
            s->binding = observed;
            s->applied = {};
            log_state(*s, "bind");
        } else if (!same_wheels(observed, s->binding)) {
            // Same vehicle, rebuilt rig: the captured pointers are stale, do not write through them.
            s->binding = observed;
            s->applied = {};
            log_state(*s, "rebind");
        } else {
            s->binding.handle = observed.handle;
        }

        // Angles are clamped, converted with the full axle distance, then all
        // four corners are scaled together so diagonals keep their plane.
        const float pitch =
            std::tan(clampf(s->state.pitch.load(), -kMaxAngle, kMaxAngle)) * kWheelbase;
        const float roll = std::tan(clampf(s->state.roll.load(), -kMaxAngle, kMaxAngle)) * kTrack;
        std::array<float, 4> target{};
        float peak = 0.0f;
        for (size_t i = 0u; i < 4u; ++i) {
            const bool left = (i == 0u || i == 2u);
            const bool front = (i < 2u);
            target[i] = wheel_lift(front, left, pitch, roll);
            if (target[i] > peak) peak = target[i];
        }
        if (peak > kMaxLift) {
            const float scale = kMaxLift / peak;
            for (auto& value : target) value *= scale;
        }
        const float slam = s->state.slam.load() ? kSlamDrop : 0.0f;
        for (auto& value : target) value = clampf(value + slam, kMaxSlam, kMaxLift);

        const double clamped_dt = dt > 0.0 ? (dt < 0.1 ? dt : 0.1) : 0.0;
        const float blend = static_cast<float>(1.0 - std::exp(-10.0 * clamped_dt));
        bool bounds = false;
        for (auto& wheel : s->binding.wheels) {
            if (wheel.hold > 0u) --wheel.hold;
        }
        for (size_t i = 0u; i < 4u; ++i) {
            s->applied[i] += (target[i] - s->applied[i]) * blend;
            auto& wheel = s->binding.wheels[i];
            const float desired = clampf(wheel.stock + s->applied[i], -1.0f, 1.0f);
            float live = 0.0f;
            if (!read_mem(wheel.runtime + 0x48u, live) || !std::isfinite(live)) continue;
            const bool moved = std::fabs(s->applied[i] - wheel.target) > kTargetEps;
            const bool drifted = std::fabs(live - desired) > kDriftEps;
            if (!moved && (!drifted || wheel.hold > 0u)) continue;
            if (!set_physics(s->base, wheel, desired)) continue;
            if (moved) {
                set_visual(s->base, wheel, desired);
                wheel.target = s->applied[i];
                bounds = true;
            }
            wheel.hold = 4u;
            float after = desired;
            if (read_mem(wheel.runtime + 0x48u, after) && std::isfinite(after)) {
                wheel.last = after;
            } else {
                wheel.last = desired;
            }
        }
        if (bounds) update_bounds(s->base, s->binding.c32);
        if ((++s->log_tick % 30u) == 0u) log_state(*s, "hold");
    } catch (...) {
    }
}

std::mutex gate;
Session* active{};
} // namespace

VISE_PLUGIN_ENTRY(const vise_host_api_v1* host, vise_plugin_info_v1* info) {
    if (!vise_host_compatible(host)) return VISE_ERR_ABI_MISMATCH;
    if (!info || !host->register_tick || !host->unregister_tick || !host->subscribe_event) {
        return VISE_ERR_INVALID_ARG;
    }
    try {
        std::lock_guard lock(gate);
        if (active) return VISE_ERR_ALREADY_REGISTERED;
        auto session = std::make_unique<Session>();
        session->host = host;
        session->inv.bind(vise::Host(host));
        init(*session);
        const bool supported = session->supported;
        *info = {sizeof(*info), VISE_ABI_MAJOR, VISE_ABI_MINOR, vise::view("workshop-hydraulics"),
                 vise::view("0.2.1"), vise::view("Vehicle Workshop")};
        if (host->register_tick(host->ctx, &on_tick, session.get(), &session->tick) != VISE_OK) {
            return VISE_ERR_UNAVAILABLE;
        }
        if (host->subscribe_event(host->ctx, vise::view(kEvent), &on_event, &session->state,
                                  &session->event) != VISE_OK) {
            host->unregister_tick(host->ctx, session->tick);
            return VISE_ERR_UNAVAILABLE;
        }
        active = session.release();
        if (!supported) return VISE_OK;
        vise::Host(host).log(VISE_LOG_INFO,
                             "[workshop-hydraulics] ready, per-wheel suspension hold via workshop:hydraulics");
        if (host->emit_event) host->emit_event(host->ctx, vise::view(kReady), vise::view("{}"), 0u);
        return VISE_OK;
    } catch (...) {
        return VISE_ERR_INTERNAL;
    }
}

VISE_PLUGIN_SHUTDOWN(const vise_host_api_v1* host) {
    std::unique_ptr<Session> session;
    {
        std::lock_guard lock(gate);
        if (!active || (host && active->host != host)) return;
        session.reset(active);
        active = nullptr;
    }
    restore(*session);
    if (vise_handle_valid(session->event))
        session->host->unsubscribe_event(session->host->ctx, session->event);
    if (vise_handle_valid(session->tick))
        session->host->unregister_tick(session->host->ctx, session->tick);
}
