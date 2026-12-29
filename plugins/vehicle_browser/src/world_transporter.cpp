#include "transporter.hpp"
#include <vise_game.hpp>
#include <algorithm>
#include <cmath>
#include <format>

namespace workshop {
namespace {
using namespace vise::natives;
using vise::game::NativeInvoker;
float smooth(float x) {
    x=std::clamp(x,0.f,1.f);
    return x*x*(3.f-2.f*x);
}
}
bool WorldTransporter::start(const vise_host_api_v1* host,uint64_t model,vise::Vec3 pos,float heading) {
    center_=pos;
    heading_=heading;
    time_=rear_=front_=0;
    NativeInvoker game(host);
    for (unsigned i=0;i<layers_.size();++i) {
        const auto name=i<2 ? std::format("vw_sparkshaft{}",i) : std::format("vw_{:016x}_{}",model,i-2);
        auto key=vise::game::model_hash64(name);
        if (!game.call<bool>(STREAMING::IS_MODEL_VALID,key)) {
            if (i>=2) continue;
            stop(host);
            return false;
        }
        if (game.invoke_void(STREAMING::REQUEST_MODEL,key)) layers_[i].model=key;
    }
    return true;
}
void WorldTransporter::stop(const vise_host_api_v1* host) {
    NativeInvoker game(host);
    int removed=0;
    for (auto& layer:layers_)
        if (layer.release(game,{center_.x,center_.y,center_.z-6.f})) ++removed;
    if (removed) vise::Host(host).log(VISE_LOG_INFO,std::format("[beam] removed {} layers",removed));
}
void WorldTransporter::update(const vise_host_api_v1* host,float age,float dt) {
    constexpr float charge=Transporter::charge, decay=Transporter::decay;
    if (age>=charge+decay) {stop(host);return;}
    if (dt>0 && std::isfinite(dt)) time_+=dt;
    NativeInvoker game(host);
    const float s=std::sin(heading_), c=std::cos(heading_);
    const vise::Vec3 stage{center_.x,center_.y,center_.z-6.f};
    const auto strength=smooth(age/.65f)*smooth((charge+decay-age)/(decay-.55f));
    const float solid=smooth((time_-.46f)/.85f)*smooth((charge+1.02f-age)/.94f);
    for (unsigned i=0;i<layers_.size();++i) {
        auto& l=layers_[i];
        if (time_>1.2f && !l.submitted) continue;
        const bool fresh=!l.object.valid();
        if (!l.resolve(game,stage,heading_)) continue;
        if (fresh) {
            vise::Host(host).log(VISE_LOG_INFO,std::format("[beam] layer {} ready {:.3f}",i,time_));
            if (i==2) {
                // Long silhouettes need light beyond the central shaft.
                alignas(16) float lo[8]{},hi[8]{};
                if (game.invoke_void(MISC::GET_MODEL_DIMENSIONS,l.model,&lo[0],&hi[0]) &&
                    std::isfinite(lo[1]) && std::isfinite(hi[1]) && lo[1]<0 && hi[1]>0) {
                    rear_=std::max(lo[1],-10.f);
                    front_=std::min(hi[1],10.f);
                }
            }
        }
        const bool shell=i>=2;
        const float phase=2.0944f*i+time_*(shell?11.f:6.f);
        const float rise=shell ? (1-solid)*(.26f*(int(i)-3))+.009f*std::sin(phase)
                               : .46f*std::min(time_,3.0f)-.38f+.14f*std::sin(phase*.46f);
        const float a=(shell?solid:strength)*(.70f+.29f*std::cos(phase));
        game.invoke_void(ENTITY::SET_ENTITY_ALPHA,l.object,int32_t(255*a),false);
        game.invoke_void(ENTITY::SET_ENTITY_COORDS_NO_OFFSET,l.object,
                         vise::Vec3{center_.x,center_.y,center_.z+rise},false,false,false,0.f);
    }
    for (float end:{rear_,front_}) {
        for (float distance=4.f;distance<std::abs(end)+1.f;distance+=2.5f) {
            const float y=std::copysign(distance,end);
            for (float x:{-1.1f,1.1f}) {
                vise::Vec3 light{center_.x+c*x-s*y,center_.y+s*x+c*y,center_.z+1.25f};
                game.invoke_void(GRAPHICS::DRAW_LIGHT_WITH_RANGE,light,52,162,255,3.f,6800.f*strength);
            }
        }
    }
    for (float side:{-1.f,1.f}) {
        for (int k=-1;k<=1;++k) {
            const float x=side*1.37f,y=k*1.52f;
            const float pulse=.82f+.18f*std::sin(time_*12+side*3+k*2);
            vise::Vec3 point{center_.x+c*x-s*y,center_.y+s*x+c*y,center_.z+.79f+.3f*std::sin(time_*4+k)};
            game.invoke_void(GRAPHICS::DRAW_LIGHT_WITH_RANGE,point,46,146,255,2.1f,4600.f*strength*pulse);
            vise::Vec3 upper{center_.x+c*side*1.15f-s*y,center_.y+s*side*1.15f+c*y,
                             center_.z+2.15f+.4f*std::cos(time_*4+k)};
            game.invoke_void(GRAPHICS::DRAW_LIGHT_WITH_RANGE,upper,50,171,255,2.3f,6900.f*strength*pulse);
        }
    }
}
}
