#pragma once
#include "effect_prop.hpp"
#include <array>
namespace workshop {
// Two shared rising beams, followed by three optional vehicle surface layers.
class WorldTransporter {
    std::array<EffectProp,5> layers_{};
    vise::Vec3 center_{};
    float heading_{},time_{},rear_{},front_{};
public:
    bool start(const vise_host_api_v1*,uint64_t,vise::Vec3,float);
    void update(const vise_host_api_v1*,float,float);
    void stop(const vise_host_api_v1*);
};
}
