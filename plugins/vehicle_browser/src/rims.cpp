#include "rims.hpp"
#include <algorithm>
#include <array>
#include <cmath>

namespace workshop {
namespace {
using vise::game::NativeInvoker;
using namespace vise::natives;

constexpr std::array slots{vise::game::joaat32("rims"), vise::game::joaat32("rims_rear")};
constexpr double interval = .1;
// The game swaps the parts a moment after the call.
constexpr double settle = 1.5;
const std::string original = "Original rims";

uint32_t current(const NativeInvoker& game, vise::NativeHandle car, uint32_t slot) {
    return game.call<uint32_t>(VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE, car, slot);
}

vise::NativeHandle drivenCar(const NativeInvoker& game) {
    const auto ped = game.call<vise::NativeHandle>(PLAYER::PLAYER_PED_ID);
    if (!ped.valid() || !game.call<bool>(PED::IS_PED_IN_ANY_VEHICLE, ped, false)) return {};
    const auto car = game.call<vise::NativeHandle>(PED::GET_VEHICLE_PED_IS_USING, ped, false);
    if (!car.valid() || game.call<vise::NativeHandle>(VEHICLE::GET_PED_IN_VEHICLE_SEAT, car, -1) != ped) return {};
    return car;
}
}

void Rims::load(RimList list) {
    list_ = std::move(list);
    models_.clear();
    for (const auto& [model, own] : list_.cars) models_[vise::game::model_hash64(model)] = model;
    // Look at the current car again. Its rims are only put on once per car.
    car_ = {};
    model_.clear();
    index_ = 0;
    pending_.reset();
    status_ = "Drive a Workshop car";
}

const std::string& Rims::name(size_t choice) const {
    return choice ? list_.rims[choice - 1].name : original;
}

size_t Rims::worn(const std::string& model) const {
    const auto saved = list_.worn.find(model);
    if (saved == list_.worn.end()) return 0;
    const auto rim = std::ranges::find(list_.rims, saved->second, &Rim::part);
    return rim == list_.rims.end() ? 0 : size_t(rim - list_.rims.begin()) + 1;
}

// One part for all wheels, or one for the front and one for the rear.
std::vector<Rims::Part> Rims::parts(size_t choice) const {
    std::vector<Part> result;
    const auto& own = list_.cars.at(model_);
    for (size_t i = 0; i < own.size(); ++i) {
        const auto part = choice ? list_.rims[choice - 1].part + (i ? "_rear" : "") : own[i];
        result.push_back({vise::game::joaat32(part), slots[i]});
    }
    return result;
}

void Rims::enter(const NativeInvoker& game, vise::NativeHandle car) {
    car_ = car;
    model_.clear();
    index_ = 0;
    status_ = "Drive a Workshop car";
    if (!car.valid()) return;
    const auto model = models_.find(game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL, car));
    if (model == models_.end()) {
        status_ = "Not for this car";
        return;
    }
    model_ = model->second;
    index_ = worn(model_);
    status_ = name(index_);
    // A car spawns with its own rims. Leave a car alone the second time, so
    // rims from the game's mod shop stay on.
    if (car == seen_) return;
    seen_ = car;
    if (index_ && std::ranges::any_of(parts(index_), [&](Part p) { return current(game, car, p.slot) != p.item; }))
        apply(game, index_, true);
}

void Rims::apply(const NativeInvoker& game, size_t choice, bool quiet) {
    auto wanted = parts(choice);
    for (auto part : wanted) {
        if (game.call<uint32_t>(VEHICLE::_GET_VEHICLE_MOD_ITEM_SLOT, part.item) == part.slot) continue;
        status_ = "Not in the game: " + name(choice);
        return;
    }
    for (auto part : wanted) game.invoke_void(VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE, car_, part.item, false);
    check_ = Check{car_, model_, name(choice), choice ? list_.rims[choice - 1].part : std::string{},
                   std::move(wanted), clock_ + settle, false, quiet};
    status_ = "Putting on " + name(choice);
}

void Rims::verify(const NativeInvoker& game) {
    if (!check_ || clock_ < check_->at) return;
    auto check = std::move(*check_);
    check_.reset();
    if (!game.call<bool>(ENTITY::DOES_ENTITY_EXIST, check.car)) return;
    bool on = true;
    for (auto part : check.parts) {
        const auto now = current(game, check.car, part.slot);
        if (now == part.item) continue;
        on = false;
        if (check.retried) continue;
        // The old rim can block the new one. Take it off and try once more.
        if (now && now != UINT32_MAX) game.invoke_void(VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE, check.car, now);
        game.invoke_void(VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE, check.car, part.item, false);
    }
    if (!on && !check.retried) {
        check.retried = true;
        check.at = clock_ + settle;
        check_ = std::move(check);
        return;
    }
    if (on && !check.quiet) {
        if (check.rim.empty()) list_.worn.erase(check.model);
        else list_.worn[check.model] = check.rim;
        save_ = list_.worn;
    }
    if (check.car == car_) status_ = on ? check.name : "Did not fit: " + check.name;
}

bool Rims::tick(const vise_host_api_v1* host, double seconds) {
    if (empty()) return false;
    if (std::isfinite(seconds) && seconds > 0) clock_ += seconds;
    if (clock_ < next_) return false;
    next_ = clock_ + interval;
    const NativeInvoker game(host);
    if (!game.ready()) return false;
    const auto before = status_;
    const auto at = index_;
    verify(game);
    if (const auto car = drivenCar(game); car != car_) enter(game, car);
    if (const auto choice = std::exchange(pending_, {}); choice && !model_.empty()) apply(game, *choice, false);
    return before != status_ || at != index_;
}
}
