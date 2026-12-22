#include "spawn.hpp"
#include <vise_game.hpp>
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
}

void Spawn::request(const std::string& id) {
    if (phase_ != Phase::Idle && phase_ != Phase::Notice) return;
    id_ = id;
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

void Spawn::tick(const vise_host_api_v1* host, double seconds) {
    if (phase_ == Phase::Idle) return;
    if (std::isfinite(seconds) && seconds > 0) elapsed_ += seconds;
    if (phase_ == Phase::Notice || phase_ == Phase::Submitted) {
        // The host creates asynchronously. Keep the model resident for three seconds.
        if (elapsed_ >= 3) finish(host, nullptr);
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
