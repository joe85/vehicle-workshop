#include "spawn.hpp"
#include <vise_game.hpp>
#include <algorithm>
#include <cmath>
#include <format>
#include <optional>

namespace workshop {
namespace {
using vise::game::NativeInvoker;
using namespace vise::natives;

// VISE 0.9.1 core/include/vise/vehicle_create.hpp and docs/luau-cookbook.md.
// VISE::_CREATE_VEHICLE takes (model, packed Vec3, radians), returning
// 1 for accepted, 0 for a busy queue, -1 for refusal. It gives no entity handle.
constexpr uint64_t createVehicle = 0x5649534543525631ULL;

template<class T, class... Args>
std::optional<T> read(const NativeInvoker& game, uint64_t native, Args... args) {
    vise::NativeCall call;
    if (!(NativeInvoker::push_arg(call, args) && ...) || !game.call_raw(native, call)
        || call.ctx.return_count < (sizeof(T) > 8 ? 2u : 1u)) return {};
    return NativeInvoker::read_return<T>(call);
}

using Vehicle = vise::NativeHandle;

// VISE's create queue returns no handle. Snapshot both handle lanes before
// submission, then look for a new matching vehicle at the submitted position.
std::optional<std::vector<Vehicle>> nearby(const NativeInvoker& game, vise::Vec3 pos) {
    const auto id = read<int32_t>(game, ITEMSETS::CREATE_ITEMSET, true);
    if (!id || !game.call<bool>(ITEMSETS::IS_ITEMSET_VALID, *id)) return {};
    struct ItemSet {
        const NativeInvoker& game;
        int32_t id;
        ~ItemSet() { game.invoke_void(ITEMSETS::DESTROY_ITEMSET, id); }
    } set{game, *id};

    // Large aircraft can settle tens of metres above their requested origin.
    const auto count = read<int32_t>(game, ENTITY::_GET_ENTITIES_NEAR_POINT, pos, 64.f, *id, 2);
    if (!count || *count < 0 || *count > 512) return {};
    std::vector<Vehicle> vehicles;
    vehicles.reserve(*count);
    for (int32_t i = 0; i < *count; ++i) {
        auto item = read<int32_t>(game, ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET, i, *id);
        if (!item) return {};
        auto vehicle = read<Vehicle>(game, MISC::_GET_VEHICLE_FROM_INDEXED_ITEM, *item);
        if (!vehicle) return {};
        if (vehicle->valid()) vehicles.push_back(*vehicle);
    }
    return vehicles;
}
}

void Spawn::request(const std::string& id, bool inside) {
    if (phase_ != Phase::Idle && phase_ != Phase::Notice) return;
    id_ = id;
    inside_ = inside;
    boarding_ = {};
    existing_.clear();
    nextScan_ = .1;
    model_ = vise::game::model_hash64(id);
    phase_ = Phase::Queued;
    elapsed_ = 0;
}

#ifdef WORKSHOP_RESPAWN_TRACE
void Spawn::trace(const vise_host_api_v1* host, std::string_view event) const {
    const auto t = std::chrono::steady_clock::now().time_since_epoch();
    vise::Host(host).log(VISE_LOG_INFO, std::format(
        "[workshop-browser] [spawn-trace] t_ms={} model={} hash=0x{:016X} {}",
        std::chrono::duration_cast<std::chrono::milliseconds>(t).count(), id_, model_, event));
}
#endif

void Spawn::finish(const vise_host_api_v1* host, const char* message) {
#ifdef WORKSHOP_RESPAWN_TRACE
    if (message) trace(host, message);
#endif
    if (phase_ == Phase::Loading || phase_ == Phase::Holding ||
        phase_ == Phase::Creating || phase_ == Phase::Submitted) {
#ifdef WORKSHOP_RESPAWN_TRACE
        trace(host, "stage=release");
#endif
        NativeInvoker(host).invoke_void(STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED, model_);
    }
    phase_ = message ? Phase::Notice : Phase::Idle;
    elapsed_ = 0;
    status_ = message ? std::string(message) + id_ : std::string{};
}

void Spawn::board(const vise_host_api_v1* host) {
    NativeInvoker game(host);
    auto stop = [&](const char* message) {
        inside_ = false;
        status_ = message + id_;
    };
    if (game.call<vise::NativeHandle>(PLAYER::PLAYER_PED_ID) != player_)
        return stop("Player changed: ");
    if (boarding_.valid()) {
        if (!game.call<bool>(ENTITY::DOES_ENTITY_EXIST, boarding_))
            return stop("Vehicle gone: ");
        if (game.call<vise::NativeHandle>(VEHICLE::GET_PED_IN_VEHICLE_SEAT, boarding_, -1) == player_)
            stop("Entered ");
        return;
    }
    auto vehicles = nearby(game, spawnPoint_);
    if (!vehicles) return stop("Vehicle lookup failed: ");
    Vehicle match{};
    for (auto v : *vehicles) {
        if (std::ranges::find(existing_, v) != existing_.end()
            || !game.call<bool>(ENTITY::DOES_ENTITY_EXIST, v)
            || game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL, v) != model_) continue;
        auto pos = read<vise::Vec3>(game, ENTITY::GET_ENTITY_COORDS, v, true);
        if (!pos || !(std::hypot(pos->x - spawnPoint_.x, pos->y - spawnPoint_.y) <= 6.f)
            || !(std::abs(pos->z - spawnPoint_.z) <= 48.f)) continue;
        if (match.valid() && match != v) return stop("Multiple matches: ");
        match = v;
    }
    if (!match.valid()) return;
    auto driver = read<vise::NativeHandle>(game, VEHICLE::GET_PED_IN_VEHICLE_SEAT, match, -1);
    if (!driver) return stop("Seat check failed: ");
    if (*driver == player_) return stop("Entered ");
    if (driver->valid()) return stop("Seat occupied: ");
    if (!game.invoke_void(TASK::TASK_WARP_PED_INTO_VEHICLE, player_, match, -1))
        return stop("Entry failed: ");
    boarding_ = match;
    status_ = "Entering " + id_;
}

void Spawn::tick(const vise_host_api_v1* host, double seconds) {
    if (phase_ == Phase::Idle) return;
    if (std::isfinite(seconds) && seconds > 0) elapsed_ += seconds;
    if (phase_ == Phase::Notice || phase_ == Phase::Submitted) {
        // Keep the original three-second residency, including after a successful warp.
        if (elapsed_ >= 3) {
            finish(host, phase_ == Phase::Submitted && inside_ ? "Entry timed out: " : nullptr);
        } else if (phase_ == Phase::Submitted && inside_ && elapsed_ >= nextScan_) {
            nextScan_ = elapsed_ + .1;
            board(host);
        }
        return;
    }

    NativeInvoker game(host);
    if (phase_ == Phase::Queued) {
        if (!game.ready()) return finish(host, "Unavailable: ");
        player_ = game.call<vise::NativeHandle>(PLAYER::PLAYER_PED_ID);
        if (!player_.valid()) return finish(host, "No player: ");
        if (!model_ || !game.call<bool>(STREAMING::IS_MODEL_VALID, model_)
            || !game.call<bool>(STREAMING::IS_MODEL_A_VEHICLE, model_))
            return finish(host, "Invalid model: ");
#ifdef WORKSHOP_RESPAWN_TRACE
        const auto prior = read<bool>(game, STREAMING::HAS_MODEL_LOADED, model_);
        trace(host, std::format("stage=before_request loaded={} repeat={}",
            !prior ? "unknown" : *prior ? "true" : "false", accepted_.contains(model_)));
#endif
        if (!game.invoke_void(STREAMING::REQUEST_MODEL, model_))
            return finish(host, "Request failed: ");
        phase_ = Phase::Loading;
#ifdef WORKSHOP_RESPAWN_TRACE
        trace(host, "stage=request_dispatched");
#endif
        elapsed_ = 0;
        status_ = "Loading " + id_;
        return;
    }

    if (phase_ != Phase::Holding && elapsed_ >= 10) return finish(host, "Timed out: ");
    auto loaded = read<bool>(game, STREAMING::HAS_MODEL_LOADED, model_);
    if (!loaded) return finish(host, "Load failed: ");
    if (!*loaded) {
        if (phase_ == Phase::Holding || phase_ == Phase::Creating)
            return finish(host, "Model unloaded: ");
        return;
    }
    if (game.call<vise::NativeHandle>(PLAYER::PLAYER_PED_ID) != player_)
        return finish(host, "Player changed: ");
#ifdef WORKSHOP_RESPAWN_TRACE
    using namespace std::chrono;
    if (phase_ == Phase::Loading) {
        trace(host, "stage=ready loaded=true");
        if (accepted_.contains(model_)) {
            phase_ = Phase::Holding;
            deadline_ = steady_clock::now() + std::chrono::seconds(10);
            countdown_ = 0;
        } else {
            phase_ = Phase::Creating;
        }
    }
    if (phase_ == Phase::Holding) {
        // Keep script ticks and VFS sampling running. The model stays requested.
        const auto left = ceil<std::chrono::seconds>(deadline_ - steady_clock::now()).count();
        if (left > 0) {
            if (left != countdown_) {
                countdown_ = static_cast<int>(left);
                status_ = std::format("Model loaded. Spawning in {}s", left);
                trace(host, std::format("stage=hold loaded=true remaining_s={}", left));
            }
            return;
        }
        trace(host, "stage=hold_complete loaded=true");
        phase_ = Phase::Creating;
        elapsed_ = 0; // Give a busy creation queue its own retry window after the hold.
    }
#endif
    auto pos = read<vise::Vec3>(game, ENTITY::GET_ENTITY_COORDS, player_, true);
    auto heading = read<float>(game, ENTITY::GET_ENTITY_HEADING, player_);
    if (!pos || !heading || !std::isfinite(*heading) || !std::isfinite(pos->x)
        || !std::isfinite(pos->y) || !std::isfinite(pos->z))
        return finish(host, "No position: ");
    pos->x -= 8.f * std::sin(*heading);
    pos->y += 8.f * std::cos(*heading);
    pos->z += .5f;
    if (inside_) {
        auto before = nearby(game, *pos);
        if (!before) return finish(host, "Vehicle lookup unavailable: ");
        existing_ = std::move(*before);
        spawnPoint_ = *pos;
    }
#ifdef WORKSHOP_RESPAWN_TRACE
    trace(host, "stage=create_call");
#endif
    const auto result = read<int32_t>(game, createVehicle, model_, *pos, *heading);
#ifdef WORKSHOP_RESPAWN_TRACE
    trace(host, result ? std::format("stage=create_return result={}", *result) : "stage=create_return failed");
#endif
    if (!result || (*result != 0 && *result != 1)) return finish(host, "Refused: ");
    if (*result == 0) return; // Busy. Try once next tick within the same deadline.
    phase_ = Phase::Submitted;
#ifdef WORKSHOP_RESPAWN_TRACE
    accepted_.insert(model_);
#endif
    elapsed_ = 0;
    status_ = "Spawning " + id_;
}
}
