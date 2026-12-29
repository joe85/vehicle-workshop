#pragma once
#include <vise_game.hpp>

namespace workshop {
// VISE queues object creation and returns a status. Resolve the handle on
// a later tick at a staging point below the map, before moving it into view.
struct EffectProp {
    uint64_t model{};
    vise::NativeHandle object{};
    bool submitted{};
    bool resolve(const vise::game::NativeInvoker&,vise::Vec3 stage,float heading);
    bool release(const vise::game::NativeInvoker&,vise::Vec3 stage);
};
}
