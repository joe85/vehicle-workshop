#pragma once
#include <array>
#include <cstdint>
#include <cstring>
#include <span>

// GTA VI 1.0.2.1 already flies VTOL aircraft: it stores the mode in a per-vehicle
// variable, "vtolstate", and eases the nozzles and thrust towards it. The player's
// button may already be bound in the game's data, so this only acts when it is not.
namespace vtol {
struct Function {
    std::uint32_t rva;
    std::array<std::uint8_t, 16> bytes;
};

// CVehicle* resolve(const scrGuid*), null unless the entity is a vehicle.
inline constexpr Function resolveVehicle{0x00D35050,
    {0x56, 0x48, 0x83, 0xec, 0x20, 0xe8, 0x76, 0x22, 0x70, 0xff, 0x48, 0x85, 0xc0, 0x74, 0x1e, 0x48}};
// bool hasVerticalFlight(uint32_t ecsHandle)
inline constexpr Function hasVerticalFlight{0x014DC350,
    {0x56, 0x48, 0x83, 0xec, 0x20, 0xe8, 0x96, 0x74, 0xb0, 0x03, 0x8b, 0x48, 0x30, 0x85, 0xc9, 0x0f}};
// bool isVertical(uint32_t ecsHandle), the requested mode, not the nozzle position.
inline constexpr Function isVertical{0x056C95A0,
    {0x56, 0x48, 0x83, 0xec, 0x30, 0xe8, 0x66, 0x97, 0x7f, 0xff, 0x48, 0x85, 0xc0, 0x74, 0x3f, 0x48}};
// void setVertical(CVehicle*, bool vertical, bool instant)
inline constexpr Function setVertical{0x00A13CF0,
    {0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x48, 0x4c, 0x8d, 0x74, 0x24, 0x28, 0x89, 0xd3}};
inline constexpr std::array functions{resolveVehicle, hasVerticalFlight, isVertical, setVertical};

inline constexpr std::uint32_t imageSize = 0x0B06D000;
inline constexpr std::size_t ecsHandleOffset = 0x9C;
inline constexpr std::size_t vehicleTypeOffset = 0xFA;
inline constexpr std::uint8_t planeType = 1;

// Check the image size and the first 16 bytes at each supplied function entry.
// at(rva) returns the 16 bytes there.
template<class At>
bool supported(std::uint32_t size, At at) {
    if (size != imageSize) return false;
    for (const auto& f : functions)
        if (std::memcmp(at(f.rva), f.bytes.data(), f.bytes.size()) != 0) return false;
    return true;
}

// One trigger per press. A button already held when flying starts is ignored.
class Press {
    bool armed_ = false;
public:
    bool sample(bool active, bool down) {
        const bool trigger = active && armed_ && down;
        armed_ = active && !down;
        return trigger;
    }
};

// Defer the gear command until release so a long press has just one effect.
enum class StickAction { None, Start, Block, Toggle, Gear };
class Stick {
    bool armed_{}, consumed_{};
    void* owner_{};
    std::uint64_t started_{};
public:
    static constexpr std::uint64_t holdMs = 650;
    bool tracking() const { return owner_ != nullptr; }
    StickAction sample(bool active, bool down, void* pilotVehicle, std::uint64_t now) {
        if (!active || (owner_ && owner_ != pilotVehicle)) {
            *this = {};
            return StickAction::None;
        }
        if (!down) {
            const bool tap = owner_ && !consumed_;
            owner_ = nullptr;
            armed_ = true;
            if (!tap) return StickAction::None;
            return now - started_ >= holdMs ? StickAction::Toggle : StickAction::Gear;
        }
        if (armed_) {
            armed_ = false;
            if (!pilotVehicle) return StickAction::None;
            owner_ = pilotVehicle;
            started_ = now;
            consumed_ = false;
            return StickAction::Start;
        }
        if (!owner_) return StickAction::None;
        if (!consumed_ && now - started_ >= holdMs) {
            consumed_ = true;
            return StickAction::Toggle;
        }
        return StickAction::Block;
    }
};

// A press waits this long for the game to change the mode by itself.
inline constexpr double grace = 0.25;

enum class Result { None, NotVtol, GameHandled, Vertical, Forward };

class Switch {
    void* vehicle_{};
    bool before_{};
    double waited_{};

    static std::uint32_t handle(const void* vehicle) {
        std::uint32_t value{};
        std::memcpy(&value, static_cast<const std::uint8_t*>(vehicle) + ecsHandleOffset, sizeof(value));
        return value;
    }
public:
    bool pending() const { return vehicle_ != nullptr; }

    template<class Game>
    static bool capable(Game& game, void* vehicle) {
        return vehicle && static_cast<const std::uint8_t*>(vehicle)[vehicleTypeOffset] == planeType
            && game.hasVerticalFlight(handle(vehicle));
    }

    // vehicle is the one the player is driving now, or null.
    template<class Game>
    Result press(Game& game, void* vehicle) {
        vehicle_ = nullptr;
        if (!capable(game, vehicle)) return Result::NotVtol;
        vehicle_ = vehicle;
        before_ = game.isVertical(handle(vehicle));
        waited_ = 0;
        return Result::None;
    }

    template<class Game>
    Result tick(Game& game, void* vehicle, double seconds) {
        if (!vehicle_) return Result::None;
        if (vehicle != vehicle_) {
            vehicle_ = nullptr;
            return Result::None;
        }
        const bool changed = game.isVertical(handle(vehicle)) != before_;
        if (seconds > 0) waited_ += seconds;
        if (!changed && waited_ < grace) return Result::None;
        vehicle_ = nullptr;
        if (changed) return Result::GameHandled;
        game.setVertical(vehicle, !before_);
        return before_ ? Result::Forward : Result::Vertical;
    }
};
}
