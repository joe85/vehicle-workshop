#include "lightning.hpp"
#include <algorithm>
#include <cmath>

namespace workshop {
using namespace vise::natives;
using vise::game::NativeInvoker;

void Lightning::prepare(const vise_host_api_v1* host,vise::Vec3 point,float heading) {
    stage_={point.x,point.y,point.z-19.f};
    heading_=heading;
    NativeInvoker game(host);
    auto request=[&](EffectProp& prop,uint64_t model) {
        if (game.call<bool>(STREAMING::IS_MODEL_VALID,model) &&
            game.invoke_void(STREAMING::REQUEST_MODEL,model)) prop.model=model;
    };
    request(bolt_,vise::game::model_hash64("vw_forked_lightning"));
    request(burst_,vise::game::model_hash64("vw_strike_embers"));
}

void Lightning::stop(const vise_host_api_v1* host) {
    NativeInvoker game(host);
    bolt_.release(game,stage_);
    burst_.release(game,stage_);
}

void Lightning::strike(const vise_host_api_v1* host,vise::Vec3 impact,double now) {
    // The game's targeted weather strike also creates an explosion. Use visual
    // props and frame-local lighting only, even if the models failed to stream.
    impact_=impact;
    struckAt_=now;
    update(host,now);
}

void Lightning::update(const vise_host_api_v1* host,double now) {
    NativeInvoker game(host);
    if (!active()) {
        if (!bolt_.object.valid()) bolt_.resolve(game,stage_,heading_);
        if (!burst_.object.valid()) burst_.resolve(game,stage_,heading_);
        return;
    }
    const float age=float(now-struckAt_);
    if (age>=.58f) {
        if (bolt_.model || burst_.model) stop(host);
        return;
    }
    auto show=[&](EffectProp& prop,float offset,float alpha) {
        if (!prop.submitted || !prop.resolve(game,stage_,heading_)) return;
        game.invoke_void(ENTITY::SET_ENTITY_ALPHA,prop.object,int32_t(255*std::clamp(alpha,0.f,1.f)),false);
        game.invoke_void(ENTITY::SET_ENTITY_COORDS_NO_OFFSET,prop.object,
                         vise::Vec3{impact_.x,impact_.y,impact_.z+offset},false,false,false,0.f);
    };
    const float drop=std::max(0.f,1.f-age/.06f);
    const float flash=std::exp(-std::max(0.f,age-.16f)*19.f);
    const float halo=std::exp(-std::max(0.f,age-.14f)*10.f);
    show(bolt_,12.f+4.f*drop*drop,(.31f-age)/.18f);
    show(burst_,-.55f+std::min(age*7.f,1.1f),std::min((age-.045f)*24.f,(.48f-age)*4.f));
    auto light=[&](float x,float y,float z,float radius,float power,int r,int g,int b) {
        vise::Vec3 pos{impact_.x+x,impact_.y+y,impact_.z+z};
        game.invoke_void(GRAPHICS::DRAW_LIGHT_WITH_RANGE,pos,r,g,b,radius,power);
    };
    for (float side : {-1.f,1.f}) {
        for (float z : {3.f,7.f,12.f,18.f,23.f})
            light(0,side*2.f,z,6.5f,180000.f*flash,169,187,255);
        light(2.4f*side,0,1.55f,6.f,125000.f*halo,195,208,255);
        light(0,3.2f*side,1.35f,6.f,108000.f*halo,215,224,255);
    }
    light(0,0,4.f,13.f,290000.f*flash,225,241,255);
    if (age>=.05f) light(0,0,.75f,5.f,220000.f*halo,255,87,14);
}
}
