#pragma once
#include "effect_prop.hpp"

namespace workshop {
class Lightning {
    EffectProp bolt_,burst_;
    vise::Vec3 impact_{},stage_{};
    float heading_{};
    double struckAt_=-1;
public:
    bool active() const { return struckAt_>=0; }
    void prepare(const vise_host_api_v1*,vise::Vec3,float);
    void strike(const vise_host_api_v1*,vise::Vec3,double);
    void update(const vise_host_api_v1*,double);
    void stop(const vise_host_api_v1*);
    bool ready(double now) const { return active() && now-struckAt_>=.115; }
};
}
