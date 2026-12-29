#pragma once
#include <vise.hpp>

namespace workshop {
enum class SpawnEffect { Instant, Transporter, Lightning };

struct SpawnSound {
    SpawnEffect effect;
    vise::Vec3 origin;
};

struct Listener {
    vise::Vec3 position, rotation;
};
}
