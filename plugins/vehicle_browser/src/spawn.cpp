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
// The renderer can still draw the donor for several frames after the HD
// flag changes. Start the request during charge to absorb the extra wait.
constexpr double detailSettle = .63;
constexpr double detailTimeout = 2.0;
constexpr uint64_t createVehicle = 0x5649534543525631ULL;
constexpr uint32_t liverySlot = vise::game::joaat32("livery");

template<class T, class... Args>
std::optional<T> read(const NativeInvoker& game, uint64_t native, Args... args) {
    vise::NativeCall call;
    if (!(NativeInvoker::push_arg(call, args) && ...) || !game.call_raw(native, call)
        || call.ctx.return_count < (sizeof(T) > 8 ? 2u : 1u)) return {};
    return NativeInvoker::read_return<T>(call);
}

using Vehicle = vise::NativeHandle;

// Mirror VISE menu's remove_vehicle_trackers. The installed-item query
// sometimes misses a tracker while the vehicle's mod kit is streaming.
void removeTrackers(const NativeInvoker& game, Vehicle vehicle) {
    using Car = vise::game::Vehicle;
    constexpr uint32_t trackers[] = {Car::kModTrackerBasic, 0x3a402c7eu, Car::kModTrackerAdvanced,
                                     0x2147f71cu, Car::kModTrackerMilitary, Car::kModSlotTracker};
    const auto fitted = game.call<uint32_t>(VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE,
                                             vehicle, Car::kModSlotTracker);
    if (fitted && fitted != UINT32_MAX && std::ranges::find(trackers, fitted) == std::end(trackers))
        Car::remove_mod_item(game, vehicle, fitted);
    for (const auto item : trackers) Car::remove_mod_item(game, vehicle, item);
}

// VISE menu's unlock_and_clear_hotwire clears both key restrictions.
// The ignition requirement is independent of the door lock on 1.0.2.1.
void giveKeys(const NativeInvoker& game, Vehicle vehicle) {
    game.invoke_void(VEHICLE::SET_VEHICLE_DOORS_LOCKED, vehicle, int32_t{1});
    game.invoke_void(VEHICLE::_SET_VEHICLE_NEEDS_KEYS, vehicle, false);
    game.invoke_void(VEHICLE::_SET_VEHICLE_NEVER_UNLOCKS, vehicle, false);
    game.invoke_void(VEHICLE::SET_VEHICLE_NEEDS_TO_BE_HOTWIRED, vehicle, false);
}

bool roadVehicle(const NativeInvoker& game, uint64_t model) {
    return game.call<bool>(VEHICLE::IS_THIS_MODEL_A_CAR,model)
        || game.call<bool>(VEHICLE::IS_THIS_MODEL_A_BIKE,model)
        || game.call<bool>(VEHICLE::IS_THIS_MODEL_A_BICYCLE,model)
        || game.call<bool>(VEHICLE::IS_THIS_MODEL_A_QUADBIKE,model);
}

// Reject missing terrain, a different road level and underwater surfaces.
// The normal and model bounds are output vectors, not packed native arguments.
std::optional<float> surface(const NativeInvoker& game, vise::Vec3 p) {
    alignas(16) float z[4]{}, normal[4]{}, water[4]{};
    const vise::Vec3 probe{p.x,p.y,p.z+3.f};
    if (!game.call<bool>(MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,probe,&z[0],&normal[0])
        || !std::isfinite(z[0]) || z[0]>p.z+1.f || z[0]<p.z-3.5f
        || !std::isfinite(normal[2]) || normal[2]<.80f) return {};
    if (game.call<bool>(WATER::GET_WATER_HEIGHT_NO_WAVES,probe,&water[0])
        && std::isfinite(water[0]) && water[0]>z[0]+.05f) return {};
    return z[0];
}

std::optional<vise::Vec3> roadSpot(const NativeInvoker& game, uint64_t model,
                                    vise::Vec3 player, float heading, const std::vector<vise::Vec3>& occupied) {
    alignas(16) float lo[8]{}, hi[8]{};
    if (!game.invoke_void(MISC::GET_MODEL_DIMENSIONS,model,&lo[0],&hi[0]) ||
        !std::isfinite(lo[2]) || lo[2]>=0 || lo[2]<-6.f || !(hi[2]>lo[2])) return {};
    const float c=std::cos(heading), s=std::sin(heading);
    const auto at=[&](float forward, float right) {
        return vise::Vec3{player.x-s*forward+c*right,player.y+c*forward+s*right,player.z};
    };
    // Prefer the usual spot. Check both axles so a bank or pier edge is
    // rejected even when the centre of the vehicle would still be on land.
    struct Offset { float ahead, right; };
    constexpr Offset places[]={{8,0},{7,4},{7,-4},{0,6},{0,-6},{-8,0}};
    const float axle=std::clamp((hi[1]-lo[1])*.32f,.6f,4.f);
    if (!std::isfinite(axle)) return {};
    for (auto [forward,right] : places) {
        auto pos=at(forward,right);
        if (std::ranges::any_of(occupied,[&](auto v) {
            return std::abs(v.z-pos.z)<3.f && std::hypot(v.x-pos.x,v.y-pos.y)<4.5f;
        })) continue;
        auto z=surface(game,pos);
        if (!z) continue;
        auto front=surface(game,at(forward+axle,right));
        auto rear=surface(game,at(forward-axle,right));
        if (!front || !rear || std::abs(*front+*rear-2.f * *z)>.35f) continue;
        pos.z=*z-lo[2]+.05f;
        return pos;
    }
    return {};
}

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

bool Spawn::request(const std::string& id, bool inside, SpawnEffect effect, uint32_t livery) {
    if (phase_ != Phase::Idle && phase_ != Phase::Notice) return false;
    id_ = id;
    livery_ = livery;
    inside_ = inside;
    watching_ = settle_ = placed_ = faded_ = false;
    effect_=effect;
    transporter_={};
    lightning_={};
    sound_.reset();
    matched_={};
    started_=detailAt_=revealAt_=-1;
    boarding_ = {};
    existing_.clear();
    nextScan_ = .1;
    model_ = vise::game::model_hash64(id);
    phase_ = Phase::Queued;
    elapsed_ = 0;
    return true;
}

#ifdef WORKSHOP_RESPAWN_TRACE
void Spawn::trace(const vise_host_api_v1* host, std::string_view event) const {
    const auto t = std::chrono::steady_clock::now().time_since_epoch();
    vise::Host(host).log(VISE_LOG_INFO, std::format(
        "[workshop-browser] [spawn-trace] t_ms={} model={} hash=0x{:016X} {}",
        std::chrono::duration_cast<std::chrono::milliseconds>(t).count(), id_, model_, event));
}
#endif

void Spawn::restoreAppearance(const vise_host_api_v1* host) {
    if (!faded_ && !hidden_) return;
    NativeInvoker game(host);
    if (game.call<bool>(ENTITY::DOES_ENTITY_EXIST,matched_)) {
        if (faded_) game.invoke_void(ENTITY::RESET_ENTITY_ALPHA,matched_);
        if (hidden_) game.invoke_void(ENTITY::SET_ENTITY_VISIBLE,matched_,true);
    }
    faded_=hidden_=false;
}

void Spawn::finish(const vise_host_api_v1* host, const char* message) {
    restoreAppearance(host);
    if (effect_==SpawnEffect::Transporter) transporter_.stop(host);
    if (effect_==SpawnEffect::Lightning) lightning_.stop(host);
    effect_=SpawnEffect::Instant;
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

// Creation scripts may reapply locks after streaming. Follow the VISE
// menu's two delayed unlocks, retaining the full handle across requests.
void Spawn::checkAccess(const vise_host_api_v1* host, double seconds) {
    if (access_.empty() || !std::isfinite(seconds) || seconds <= 0) return;
    NativeInvoker game(host);
    std::erase_if(access_, [&](AccessCheck& check) {
        check.age += seconds;
        constexpr double stages[] = {.15, .50, 1.20, 4.50};
        const bool strip = check.trackerStage < std::size(stages) && check.age >= stages[check.trackerStage];
        if (!strip && check.age < check.nextPoll) return false;
        check.nextPoll = check.age + .25;
        const auto v = check.vehicle;
        if (game.call<Vehicle>(PLAYER::PLAYER_PED_ID) != check.player ||
            !game.call<bool>(ENTITY::DOES_ENTITY_EXIST, v) ||
            game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL, v) != check.model) return true;
        auto driver = read<Vehicle>(game, VEHICLE::GET_PED_IN_VEHICLE_SEAT, v, -1);
        if (!driver || (driver->valid() && *driver != check.player)) return true;
        if (strip) {
            removeTrackers(game, v);
            ++check.trackerStage;
        }
        if (check.unlocks < 2 && check.age >= (check.unlocks ? 4.5 : 1.2)) {
            giveKeys(game, v);
            check.unlocks = check.age >= 4.5 ? 2 : 1;
        }
        // Match VISE's ignition on entry, including when the player walks
        // over later. Starting the engine can mark even an unlocked car as
        // stolen. Clear it after ignition, then leave the controls alone.
        if (*driver == check.player) {
            if (!check.started) {
                game.invoke_void(VEHICLE::SET_VEHICLE_ENGINE_ON, v, true, true, false);
                check.started = true;
                return false; // Theft state is applied on the following game tick.
            }
            if (game.call<bool>(VEHICLE::IS_VEHICLE_STOLEN, v))
                game.invoke_void(VEHICLE::SET_VEHICLE_IS_STOLEN, v, false);
        }
        return (check.started && check.unlocks == 2 && check.age >= 4.75) || check.age >= 120.;
    });
}

void Spawn::finalizeVehicle(const vise_host_api_v1* host) {
    NativeInvoker game(host);
    auto stop = [&](const char* message) {
        restoreAppearance(host);
        watching_ = inside_ = settle_ = false;
        if (revealAt_<0) revealAt_=elapsed_;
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
    Vehicle match=matched_;
    if (match.valid() && !game.call<bool>(ENTITY::DOES_ENTITY_EXIST,match))
        return stop("Vehicle gone: ");
    if (!match.valid()) {
        auto vehicles = nearby(game, spawnPoint_);
        if (!vehicles) return stop("Vehicle lookup failed: ");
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
    }
    // Only touch the one newly-created model we identified, never a prior
    // spawn or another vehicle that has already acquired a driver.
    auto driver = read<vise::NativeHandle>(game, VEHICLE::GET_PED_IN_VEHICLE_SEAT, match, -1);
    if (!driver) return stop("Seat check failed: ");
    if (*driver == player_) return stop("Entered ");
    if (driver->valid()) return stop("Seat occupied: ");
    const bool firstMatch = !matched_.valid();
    auto equipWrap = [&] {
        const auto current = read<uint32_t>(game, VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE, match, liverySlot);
        if (current && *current != livery_)
            game.invoke_void(VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE, match, livery_, false);
    };
    if (firstMatch) {
        matched_=match;
        game.invoke_void(VEHICLE::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER, match, true);
        game.invoke_void(VEHICLE::SET_VEHICLE_IS_STOLEN, match, false);
        giveKeys(game, match);
        removeTrackers(game, match);
        if (access_.size() >= 8) access_.erase(access_.begin());
        access_.push_back({match, player_, model_});
        game.invoke_void(VEHICLE::REQUEST_VEHICLE_HIGH_DETAIL_MODEL,match);
        if (livery_) equipWrap();
    }
    if (settle_ && !placed_ && (!faded_ || elapsed_<.85))
        placed_=game.call<bool>(VEHICLE::SET_VEHICLE_ON_GROUND_PROPERLY,match,true,0,true);

    // The base model can be resident several frames before its detailed mesh.
    // Only suppress the new, unoccupied vehicle and always bound the wait.
    if (revealAt_<0) {
        const bool hd=game.call<bool>(VEHICLE::IS_VEHICLE_HIGH_DETAIL,match);
        if (!hd) detailAt_=-1;
        else if (detailAt_<0) detailAt_=elapsed_;
        const bool waitForMesh=effect_!=SpawnEffect::Instant || hidden_ || faded_;
        if (elapsed_<detailTimeout && (!hd || (waitForMesh && elapsed_-detailAt_<detailSettle))) {
            // Alpha alone leaves the low-detail proxy visible. Reassert the
            // visibility flag through the model swap, only on our new handle.
            hidden_=game.invoke_void(ENTITY::SET_ENTITY_VISIBLE,match,false) || hidden_;
            if (!faded_) faded_=game.invoke_void(ENTITY::SET_ENTITY_ALPHA,match,0,false);
            return;
        }
        if (effect_==SpawnEffect::Lightning) {
            if (!lightning_.active()) {
                auto impact=spawnPoint_;
                if (auto ground=surface(game,impact)) impact.z=*ground;
                lightning_.strike(host,impact,elapsed_);
                sound_=SpawnSound{effect_,impact};
            }
            if (!lightning_.ready(elapsed_)) return;
        }
        revealAt_=elapsed_;
        // Streaming the HD body can reset the slot. Recheck once before
        // revealing the car, then leave later mod-shop choices alone.
        if (livery_) {
            if (!firstMatch) equipWrap();
            // Before creation this request can load only the preview mip.
            // Ask for the full artwork once the new vehicle owns the item.
            game.invoke_void(VEHICLE::_PRELOAD_MOD_ITEM_ASSET, livery_);
        } else {
            const auto item = read<uint32_t>(game, VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE,
                                             match, liverySlot);
            if (item && *item && *item != UINT32_MAX) game.invoke_void(VEHICLE::_PRELOAD_MOD_ITEM_ASSET, *item);
        }
        vise::Host(host).log(VISE_LOG_INFO,std::format("[workshop-browser] Reveal {} at {:.3f}s HD={}",id_,elapsed_,hd));
    }
    const double fadeAge=(elapsed_-revealAt_)*Transporter::rate;
    if (effect_==SpawnEffect::Transporter && fadeAge<Transporter::fade) {
        const double t=fadeAge/Transporter::fade;
        // Imported paint reads nearly solid well below 255. Spend more of
        // the reveal at low alpha so the silhouette builds gradually.
        const double opacity=t<.75 ? .4*t : .30+2.8*(t-.75);
        faded_=game.invoke_void(ENTITY::SET_ENTITY_ALPHA,match,int32_t(255*opacity),false) || faded_;
        if (hidden_ && game.invoke_void(ENTITY::SET_ENTITY_VISIBLE,match,true)) hidden_=false;
        return;
    }
    restoreAppearance(host);
    if (settle_ && !placed_ && elapsed_<.75) return;
    if (!inside_) return stop((placed_ || !settle_) ? "Spawned " : "Check placement: ");
    settle_=false;
    if (!game.invoke_void(TASK::TASK_WARP_PED_INTO_VEHICLE, player_, match, -1))
        return stop("Entry failed: ");
    boarding_ = match;
    status_ = "Entering " + id_;
}

void Spawn::tick(const vise_host_api_v1* host, double seconds) {
    checkAccess(host, seconds);
    if (phase_ == Phase::Idle) return;
    if (std::isfinite(seconds) && seconds > 0) elapsed_ += seconds;
    if (phase_ == Phase::Notice || phase_ == Phase::Submitted) {
        if (effect_==SpawnEffect::Lightning) lightning_.update(host,elapsed_);
        // Hold the shimmer at full strength until the mesh is ready to appear.
        if (effect_==SpawnEffect::Transporter) {
            const auto wait=revealAt_<0 ? elapsed_ : revealAt_;
            const float age=std::min(Transporter::charge,float(started_+elapsed_)*Transporter::rate);
            transporter_.update(host,age+float(std::max(0.,elapsed_-wait))*Transporter::rate,float(seconds)*Transporter::rate);
        }
        // Allow the entire fade and tail even after a slow stream.
        const double residency=effect_==SpawnEffect::Transporter ? detailTimeout+Transporter::decay/Transporter::rate+.25 : 3.;
        if (elapsed_ >= residency) {
            finish(host, phase_ == Phase::Submitted && inside_ ? "Entry timed out: " : nullptr);
        } else if (phase_ == Phase::Submitted && watching_ && elapsed_ >= nextScan_) {
            nextScan_ = elapsed_ + (elapsed_<.25 || matched_.valid() ? 0. : .1);
            finalizeVehicle(host);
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
        if (livery_ && game.call<uint32_t>(VEHICLE::_GET_VEHICLE_MOD_ITEM_SLOT, livery_) != liverySlot)
            livery_ = 0;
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
    if (started_<0) {
        auto pos = read<vise::Vec3>(game, ENTITY::GET_ENTITY_COORDS, player_, true);
        auto heading = read<float>(game, ENTITY::GET_ENTITY_HEADING, player_);
        if (!pos || !heading || !std::isfinite(*heading) || !std::isfinite(pos->x)
            || !std::isfinite(pos->y) || !std::isfinite(pos->z))
            return finish(host, "No position: ");
        settle_=roadVehicle(game,model_);
        if (settle_) {
            std::vector<vise::Vec3> occupied;
            if (auto cars=nearby(game,*pos)) {
                for (auto car:*cars) {
                    auto v=read<vise::Vec3>(game,ENTITY::GET_ENTITY_COORDS,car,true);
                    if (v) occupied.push_back(*v);
                }
            }
            pos=roadSpot(game,model_,*pos,*heading,occupied);
            if (!pos) return finish(host,"No suitable ground nearby: ");
        } else {
            pos->x -= 8.f * std::sin(*heading);
            pos->y += 8.f * std::cos(*heading);
            pos->z += .5f;
        }
        spawnPoint_=*pos;
        heading_=*heading;
        started_=elapsed_;
        if (effect_==SpawnEffect::Lightning) lightning_.prepare(host,spawnPoint_,heading_);
        if (effect_==SpawnEffect::Transporter) {
            transporter_.start(host,model_,spawnPoint_,heading_);
            sound_=SpawnSound{effect_,spawnPoint_};
        }
    }
    if (effect_==SpawnEffect::Transporter) {
        const auto age=float(elapsed_-started_)*Transporter::rate;
        transporter_.update(host,std::min(age,Transporter::charge),float(seconds)*Transporter::rate);
        if (age<Transporter::charge-detailSettle*Transporter::rate) return;
    }
    watching_=true;
    {
        auto before = nearby(game, spawnPoint_);
        if (!before) return finish(host, "Vehicle lookup unavailable: ");
        existing_ = std::move(*before);
    }
#ifdef WORKSHOP_RESPAWN_TRACE
    trace(host, "stage=create_call");
#endif
    const auto result = read<int32_t>(game, createVehicle, model_, spawnPoint_, heading_);
#ifdef WORKSHOP_RESPAWN_TRACE
    trace(host, result ? std::format("stage=create_return result={}", *result) : "stage=create_return failed");
#endif
    if (!result || (*result != 0 && *result != 1)) return finish(host, "Refused: ");
    if (*result == 0) return; // Busy. Try once next tick within the same deadline.
    started_=elapsed_-started_; // Charge already elapsed before the create queue accepted.
    phase_ = Phase::Submitted;
    nextScan_=0;
#ifdef WORKSHOP_RESPAWN_TRACE
    accepted_.insert(model_);
#endif
    elapsed_ = 0;
    status_ = "Spawning " + id_;
}
}
