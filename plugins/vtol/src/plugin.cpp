#include "vtol.hpp"
#include <vise_game.hpp>
#include <windows.h>
#include <Xinput.h>
#include <sdl3_gamepad.hpp>
#include <bit>
#include <algorithm>
#include <cstdio>
#include <memory>
#include <mutex>
#include <string_view>

namespace {
using vise::game::NativeInvoker;
using namespace vise::natives;

// Keep C++ objects out of functions that use __try.
void* callResolve(std::uintptr_t fn, const vise::NativeHandle* handle) noexcept {
    __try {
        return reinterpret_cast<void* (*)(const vise::NativeHandle*)>(fn)(handle);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return nullptr;
    }
}

struct Game {
    std::uintptr_t base{};

    static Game find(const vise_host_api_v1* api) noexcept {
        const vise::Host host(api);
        // The process executable is the runner. VISE identifies the game
        // separately and supplies its mapped image during plugin startup.
        vise_target_image_info_v1 image{};
        if (host.target_image(&image) != VISE_OK || !image.base_address) {
            host.log(VISE_LOG_ERROR, "[workshop-vtol] VISE has no matched game image");
            return {};
        }
        if (!image.build.data || std::string_view(image.build.data, image.build.len) != "1.0.2.1"
            || image.coff_timestamp != 0x6AF783D4u || image.image_size != vtol::imageSize) {
            host.log(VISE_LOG_ERROR, "[workshop-vtol] unsupported game image, expected 1.0.2.1");
            return {};
        }
        const auto base = static_cast<std::uintptr_t>(image.base_address);
        if (!vtol::supported(vtol::imageSize, [base](std::uint32_t rva) {
                return reinterpret_cast<const void*>(base + rva);
            })) {
            host.log(VISE_LOG_ERROR, "[workshop-vtol] game function signature mismatch, disabled");
            return {};
        }
        return {base};
    }
    void* resolve(vise::NativeHandle handle) const noexcept {
        return callResolve(base + vtol::resolveVehicle.rva, &handle);
    }
    bool hasVerticalFlight(std::uint32_t handle) const noexcept {
        return reinterpret_cast<bool (*)(std::uint32_t)>(base + vtol::hasVerticalFlight.rva)(handle);
    }
    bool isVertical(std::uint32_t handle) const noexcept {
        return reinterpret_cast<bool (*)(std::uint32_t)>(base + vtol::isVertical.rva)(handle);
    }
    void setVertical(void* vehicle, bool vertical) const noexcept {
        // Not instant: the game eases the nozzles at the handling record's own rate.
        reinterpret_cast<void (*)(void*, bool, bool)>(base + vtol::setVertical.rva)(vehicle, vertical, false);
    }
};

// The runner exposes PlayStation controllers through SDL3. Prefer the
// same physical pad as the menu and never count a mirrored XInput press twice.
enum class Pad { Missing, Up, Down };
Pad leftStick(vise_menu::Sdl3GamepadPoller& sdl, ULONGLONG now) {
    vise_menu::GamepadSnapshot snapshot;
    if (sdl.poll(static_cast<std::int64_t>(now), snapshot))
        return snapshot.has_button(vise_menu::kPadBtnL3) ? Pad::Down : Pad::Up;
    using ReadPad = DWORD(WINAPI*)(DWORD, XINPUT_STATE*);
    const auto module = GetModuleHandleW(L"xinput1_4.dll");
    const auto read = module ? std::bit_cast<ReadPad>(GetProcAddress(module, "XInputGetState")) : nullptr;
    if (!read) return Pad::Missing;
    XINPUT_STATE state{};
    bool connected = false;
    for (DWORD slot = 0; slot < XUSER_MAX_COUNT; ++slot) {
        if (read(slot, &state) != ERROR_SUCCESS) continue;
        connected = true;
        if (state.Gamepad.wButtons & XINPUT_GAMEPAD_LEFT_THUMB) return Pad::Down;
    }
    return connected ? Pad::Up : Pad::Missing;
}

bool gameFocused() {
    DWORD process{};
    GetWindowThreadProcessId(GetForegroundWindow(), &process);
    return process == GetCurrentProcessId();
}

struct Session {
    const vise_host_api_v1* host;
    vise_handle_t tick{};
    Game game;
    vtol::Press key;
    vise_menu::Sdl3GamepadPoller sdl;
    vtol::Stick stick;
    vtol::Switch mode;
    vise_handle_t hud{};
    const char* source = "";
    const char* notice = "";
    ULONGLONG until{};
    bool warning{};
    unsigned attempt{};

    void notify(const char* text, bool warn = false) {
        notice = text;
        until = GetTickCount64() + 3500;
        warning = warn;
        char line[180]{};
        std::snprintf(line, sizeof(line), "[workshop-vtol] #%u %s - %s", attempt, source, text);
        vise::Host(host).log(warn ? VISE_LOG_WARN : VISE_LOG_INFO, line);
    }

    void paint(const vise_draw_api_v1& d) const {
        if (GetTickCount64() >= until ||
            d.size < offsetof(vise_draw_api_v1, measure_text_px) + sizeof(d.measure_text_px)
            || !d.draw_rect || !d.draw_text_px || d.viewport_width < 1 || d.viewport_height < 1)
            return;
        const float scale = std::min(d.viewport_width / 1400.f, d.viewport_height / 930.f);
        const float width = 430 * scale;
        const float x = d.viewport_width * .955f - width, y = d.viewport_height * .115f;
        const float r = warning ? 1.f : .32f, g = warning ? .68f : .84f, b = warning ? .25f : 1.f;
        d.draw_rect(d.ctx, x, y, width, 80*scale, .035f, .05f, .085f, .95f, 6*scale);
        d.draw_rect(d.ctx, x, y+8*scale, 4*scale, 64*scale, r, g, b, 1, 2*scale);
        char title[64]{};
        std::snprintf(title, sizeof(title), "VTOL    /    %s    /    #%u", source, attempt);
        d.draw_text_px(d.ctx, x+18*scale, y+12*scale, vise::view(title),
            16*scale, VISE_TEXT_WEIGHT_SEMIBOLD, r, g, b, 1, VISE_TEXT_ALIGN_LEFT);
        float size = 20*scale, tw{}, th{};
        if (d.measure_text_px) {
            d.measure_text_px(d.ctx, vise::view(notice), size, VISE_TEXT_WEIGHT_REGULAR, &tw, &th);
            if (tw > width-36*scale) size *= (width-36*scale)/tw;
        }
        d.draw_text_px(d.ctx, x+18*scale, y+40*scale, vise::view(notice),
            size, VISE_TEXT_WEIGHT_REGULAR, 1, 1, 1, 1, VISE_TEXT_ALIGN_LEFT);
    }

    // The vehicle the player is driving, or null.
    void* driving() const {
        NativeInvoker natives(host);
        if (!natives.ready()) return nullptr;
        const auto ped = natives.call<vise::NativeHandle>(PLAYER::PLAYER_PED_ID);
        if (!ped.valid() || !natives.call<bool>(PED::IS_PED_IN_ANY_VEHICLE, ped, false)) return nullptr;
        const auto vehicle = natives.call<vise::NativeHandle>(PED::GET_VEHICLE_PED_IS_USING, ped, false);
        if (!vehicle.valid()
            || natives.call<vise::NativeHandle>(VEHICLE::GET_PED_IN_VEHICLE_SEAT, vehicle, std::int32_t{-1}) != ped)
            return nullptr;
        return game.resolve(vehicle);
    }

    void poll(double seconds) {
        const bool focused = gameFocused() && !vise::Host(host).is_menu_open();
        const bool e = key.sample(focused, focused && (GetAsyncKeyState('E') & 0x8000));
        const auto now = GetTickCount64();
        const auto pad = focused ? leftStick(sdl, now) : Pad::Missing;
        const bool down = pad == Pad::Down;
        auto* vehicle = focused && (down || stick.tracking() || e || mode.pending()) ? driving() : nullptr;
        const bool plane = vehicle &&
            static_cast<const std::uint8_t*>(vehicle)[vtol::vehicleTypeOffset] == vtol::planeType;
        using Action = vtol::StickAction;
        auto action = stick.sample(pad != Pad::Missing, down, plane ? vehicle : nullptr, now);
        if (action == Action::Start) {
            // Only intercept gear input on a confirmed VTOL plane. Don't
            // carry a press into a new vehicle or out of the menu.
            if (!vtol::Switch::capable(game, vehicle) || mode.pending() || e) {
                stick = {};
                action = Action::None;
            }
        }
        constexpr auto gear = vise::game::joaat32("INPUT_VEH_FLY_UNDERCARRIAGE");
        NativeInvoker natives(host);
        if (action != Action::None && down) {
            if (!natives.invoke_void(PAD::DISABLE_CONTROL_ACTION, 0, gear, true)) {
                stick = {};
                action = Action::None;
                vise::Host(host).log(VISE_LOG_WARN, "[workshop-vtol] could not defer gear control");
            }
        }
        if (action == Action::Start) {
            source = "L3";
            ++attempt;
            notify("Hold for VTOL or release for gear");
        } else if (action == Action::Gear) {
            until = 0;
            if (!natives.call<bool>(PAD::SET_CONTROL_VALUE_NEXT_FRAME, 0, gear, 1.0f))
                notify("Landing gear input rejected", true);
            else
                vise::Host(host).log(VISE_LOG_INFO, "[workshop-vtol] L3 tap - landing gear requested");
        }
        if (!mode.pending()) {
            if (!plane || (!e && action != Action::Toggle)) return;
            if (e) {
                stick = {};
                source = "E";
                ++attempt;
            }
            notify("Checking flight mode...");
            if (mode.press(game, vehicle) == vtol::Result::NotVtol)
                notify("No vertical flight component detected", true);
            return;
        }
        switch (mode.tick(game, vehicle, seconds)) {
            case vtol::Result::Vertical: notify("Vertical flight requested"); break;
            case vtol::Result::Forward: notify("Forward flight requested"); break;
            case vtol::Result::GameHandled: notify("Game changed the flight mode"); break;
            default:
                if (!mode.pending()) notify("Flight mode change canceled", true);
                break;
        }
    }
};

std::mutex gate;
Session* active{};

void onHud(void* user, const vise_draw_api_v1* draw) noexcept {
    try {
        std::lock_guard lock(gate);
        if (active && active == user && draw) active->paint(*draw);
    } catch (...) {
        // HUD callbacks must not propagate exceptions to VISE.
    }
}

void onTick(void* user, double seconds) noexcept {
    try {
        std::lock_guard lock(gate);
        if (active && active == user) active->poll(seconds);
    } catch (...) {
        // Never propagate a C++ exception across a VISE callback.
    }
}
}

VISE_PLUGIN_ENTRY(const vise_host_api_v1* host, vise_plugin_info_v1* info) {
    if (!vise_host_compatible(host)) return VISE_ERR_ABI_MISMATCH;
    if (!info || !host->register_tick || !host->unregister_tick) return VISE_ERR_INVALID_ARG;
    try {
        std::lock_guard lock(gate);
        if (active) return VISE_ERR_ALREADY_REGISTERED;
        const auto game = Game::find(host);
        if (!game.base) return VISE_ERR_UNAVAILABLE;
        auto session = std::make_unique<Session>(host, vise_handle_t{}, game);
        *info = {sizeof(*info), VISE_ABI_MAJOR, VISE_ABI_MINOR, vise::view("workshop-vtol"),
                 vise::view("0.1.3"), vise::view("Vehicle Workshop")};
        const auto status = host->register_tick(host->ctx, &onTick, session.get(), &session->tick);
        if (status != VISE_OK) return status;
        if (!host->register_hud || !host->unregister_hud ||
            host->register_hud(host->ctx, &onHud, session.get(), &session->hud) != VISE_OK) {
            session->hud = {};
            vise::Host(host).log(VISE_LOG_WARN, "[workshop-vtol] HUD unavailable, using log only");
        }
        active = session.release();
        vise::Host(host).log(VISE_LOG_INFO, "[workshop-vtol] ready for 1.0.2.1, E or hold L3 for 650 ms");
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
    if (vise_handle_valid(session->hud)) session->host->unregister_hud(session->host->ctx, session->hud);
    if (vise_handle_valid(session->tick)) session->host->unregister_tick(session->host->ctx, session->tick);
}
