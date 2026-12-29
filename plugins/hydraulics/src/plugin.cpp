// Vehicle Workshop hydraulics subplugin: the Luau controller sends the held
// attitude here; this applies it to the player's vehicle with native calls.
#include <vise.h>
#include <vise_game.hpp>
#include <windows.h>
#include <atomic>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <mutex>
#include <string_view>

namespace {
using namespace vise::natives;

struct State {
    std::atomic<bool> active{false};
    std::atomic<int> mode{0}; // 0 rotation, 1 force
    std::atomic<float> pitch{0.f};
    std::atomic<float> roll{0.f};
};

constexpr char kEvent[] = "workshop:hydraulics";
constexpr char kReady[] = "workshop:hydraulics:ready";
constexpr float kForce = 4000.f;

bool read_number(std::string_view json, const char* key, float& out) {
    const std::string needle = std::string("\"") + key + "\":";
    const auto at = json.find(needle);
    if (at == std::string_view::npos) return false;
    const char* begin = json.data() + at + needle.size();
    char* end = nullptr;
    const float value = std::strtof(begin, &end);
    if (end == begin) return false;
    out = value;
    return true;
}

void on_event(void* user, vise_str_view_t, vise_str_view_t payload) noexcept {
    auto* state = static_cast<State*>(user);
    if (!state) return;
    try {
        const std::string_view json(payload.data ? payload.data : "", payload.len);
        state->active.store(json.find("\"active\":true") != std::string_view::npos);
        state->mode.store(json.find("\"mode\":\"force\"") != std::string_view::npos ? 1 : 0);
        float value = 0.f;
        if (read_number(json, "pitch", value)) state->pitch.store(value);
        if (read_number(json, "roll", value)) state->roll.store(value);
    } catch (...) {
    }
}

void apply_force(vise::game::NativeInvoker& inv, vise::NativeHandle car, float x, float y, float dir) {
    inv.invoke_void(ENTITY::APPLY_FORCE_TO_ENTITY, car, 0, vise::Vec3{0.f, 0.f, kForce * dir},
                    vise::Vec3{x, y, 0.f}, -1, true, true, true, false, false);
}

void apply(vise::game::NativeInvoker& inv, vise::NativeHandle car, const State& state) {
    if (!state.active.load()) return;
    const float pitch = state.pitch.load();
    const float roll = state.roll.load();
    if (state.mode.load() == 1) {
        if (pitch > 0.f) { apply_force(inv, car, 0.f, 1.5f, 1.f); apply_force(inv, car, 0.f, -1.5f, -1.f); }
        else if (pitch < 0.f) { apply_force(inv, car, 0.f, 1.5f, -1.f); apply_force(inv, car, 0.f, -1.5f, 1.f); }
        if (roll > 0.f) { apply_force(inv, car, 0.9f, 0.f, 1.f); apply_force(inv, car, -0.9f, 0.f, -1.f); }
        else if (roll < 0.f) { apply_force(inv, car, 0.9f, 0.f, -1.f); apply_force(inv, car, -0.9f, 0.f, 1.f); }
        return;
    }
    if (pitch == 0.f && roll == 0.f) return;
    const auto rot = inv.call<vise::Vec3>(ENTITY::GET_ENTITY_ROTATION, car, 2);
    inv.invoke_void(ENTITY::SET_ENTITY_ROTATION, car,
                    vise::Vec3{rot.x + (pitch - rot.x) * 0.2f, rot.y + (roll - rot.y) * 0.2f, rot.z},
                    2, true);
}

struct Session {
    const vise_host_api_v1* host{};
    vise::game::NativeInvoker inv;
    State state;
    vise_handle_t tick{};
    vise_handle_t event{};
    unsigned ready{};
};

void on_tick(void* user, double) noexcept {
    auto* session = static_cast<Session*>(user);
    if (!session) return;
    try {
        if ((++session->ready % 120u) == 0u && session->host->emit_event) {
            session->host->emit_event(session->host->ctx, vise::view(kReady), vise::view("{}"), 0u);
        }
        if (!session->state.active.load()) return;
        const auto ped = session->inv.call<vise::NativeHandle>(PLAYER::GET_PLAYER_PED, 0);
        if (!ped.valid()) return;
        const auto car = session->inv.call<vise::NativeHandle>(PED::GET_VEHICLE_PED_IS_USING, ped, false);
        if (!car.valid()) return;
        const auto driver = session->inv.call<vise::NativeHandle>(VEHICLE::GET_PED_IN_VEHICLE_SEAT, car, -1);
        if (!(driver == ped)) return;
        apply(session->inv, car, session->state);
    } catch (...) {
    }
}

std::mutex gate;
Session* active{};
}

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
        *info = {sizeof(*info), VISE_ABI_MAJOR, VISE_ABI_MINOR, vise::view("workshop-hydraulics"),
                 vise::view("0.1.7"), vise::view("Vehicle Workshop")};
        if (host->register_tick(host->ctx, &on_tick, session.get(), &session->tick) != VISE_OK) {
            return VISE_ERR_UNAVAILABLE;
        }
        if (host->subscribe_event(host->ctx, vise::view(kEvent), &on_event, &session->state,
                                  &session->event) != VISE_OK) {
            host->unregister_tick(host->ctx, session->tick);
            return VISE_ERR_UNAVAILABLE;
        }
        active = session.release();
        vise::Host(host).log(VISE_LOG_INFO, "[workshop-hydraulics] ready, hold events via workshop:hydraulics");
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
    if (vise_handle_valid(session->event)) session->host->unsubscribe_event(session->host->ctx, session->event);
    if (vise_handle_valid(session->tick)) session->host->unregister_tick(session->host->ctx, session->tick);
}
