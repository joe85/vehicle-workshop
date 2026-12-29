#include "transporter.hpp"
#include <vise_game.hpp>
#include <algorithm>
#include <cmath>

namespace workshop {
namespace {
float smooth(float v) {
    v=std::clamp(v,0.f,1.f);
    return v*v*(3.f-2.f*v);
}
float noise(uint32_t seed) {
    seed^=seed>>16;
    seed*=0x7feb352du;
    seed^=seed>>15;
    seed*=0x846ca68bu;
    seed^=seed>>16;
    return float(seed>>8)/16777216.f;
}
}

void Transporter::start(const vise_host_api_v1* host,uint64_t model,vise::Vec3 pos,float heading) {
    visible_=false;
    world_=models_.start(host,model,pos,heading);
    if (world_) return;
    center_=pos;
    heading_=heading;
    alignas(16) float lo[8]{},hi[8]{};
    vise::game::NativeInvoker(host).invoke_void(vise::natives::MISC::GET_MODEL_DIMENSIONS,model,&lo[0],&hi[0]);
    auto size=[](float v,float fallback,float limit) {
        return std::isfinite(v) && v>.3f ? std::min(v,limit) : fallback;
    };
    width_=size(hi[0]-lo[0],2.f,7.f)*.59f;
    length_=size(hi[1]-lo[1],4.8f,10.f)*.58f;
    height_=size(hi[2]-lo[2],1.6f,4.f);
    bottom_=pos.z-size(-lo[2],.34f,3.f);
}

void Transporter::stop(const vise_host_api_v1* host) {
    if (world_) models_.stop(host);
    world_=visible_=false;
}

void Transporter::update(const vise_host_api_v1* host,float age,float dt) {
    visible_=false;
    if (world_) return models_.update(host,age,dt);
    if (age<=0 || age>=charge+decay) return;
    age_=age;
    // Only the brightness envelope pauses while the vehicle streams.
    if (std::isfinite(dt) && dt>0) motion_+=dt;
    // Hold through the first part of the car's fade, then linger after
    // it becomes solid. The caller holds age at charge while streaming.
    strength_=smooth(age/.75f)*smooth((charge+decay-age)/(decay-.55f));
    const float s=std::sin(heading_),c=std::cos(heading_);
    vise::game::NativeInvoker game(host);
    using namespace vise::natives;
    // Two cool light sources illuminate the pavement and adjacent bodywork.
    for (float side : {-1.f,1.f}) {
        vise::Vec3 pos{center_.x-s*length_*.54f*side,center_.y+c*length_*.54f*side,bottom_+height_*.75f};
        game.invoke_void(GRAPHICS::DRAW_LIGHT_WITH_RANGE,pos,65,161,255,5.f,1800.f*strength_);
    }
    // Project a local box once per frame, then interpolate the particles
    // inside it. Avoid a native call for each individual spark.
    for (unsigned i=0;i<8;++i) {
        const float x=i&1 ? width_ : -width_,y=i&2 ? length_ : -length_;
        vise::Vec3 point{center_.x+c*x-s*y,center_.y+s*x+c*y,bottom_+(i&4 ? height_ : 0.f)};
        auto& p=corners_[i];
        if (!game.call<bool>(GRAPHICS::GET_SCREEN_COORD_FROM_WORLD_COORD,point,&p.x,&p.y)
            || !std::isfinite(p.x) || !std::isfinite(p.y)) return;
    }
    visible_=true;
}

void Transporter::draw(const vise_draw_api_v1& d) const {
    if (!visible_ || !d.draw_line || !d.draw_rect) return;
    const float scale=d.viewport_height/1080.f;
    auto mix=[](Point a,Point b,float t) {return Point{a.x+t*(b.x-a.x),a.y+t*(b.y-a.y)};};
    auto project=[&](float x,float y,float z) {
        auto layer=[&](const Point* p) {return mix(mix(p[0],p[1],x),mix(p[2],p[3],x),y);};
        auto v=mix(layer(corners_.data()),layer(corners_.data()+4),z);
        return Point{v.x*d.viewport_width,v.y*d.viewport_height};
    };
    const float a=strength_;
    const float pulse=std::exp(-20.f*(age_-charge)*(age_-charge));
    // Soft luminous vertical filaments, staggered at the top and bottom.
    for (unsigned i=1;i<=96;++i) {
        const float angle=i*2.399963f,rad=.5f*std::sqrt(i/96.f);
        const float x=.5f+rad*std::cos(angle), y=.5f+rad*std::sin(angle);
        const float phase=noise(i)*6.28f+motion_*4;
        const float intensity=.7f+.3f*std::sin(phase);
        const float top=1.45f+noise(i+300)*1.7f;
        for (int j=0;j<12;++j) {
            const float t=j/12.f;
            auto from=project(x,y,t*top),to=project(x,y,(t+1.f/12)*top);
            const float alpha=a*intensity*(1.f-smooth(t))* (.65f+.35f*pulse);
            d.draw_line(d.ctx,from.x,from.y,to.x,to.y,.18f,.52f,1.f,.085f*alpha,24.f*scale);
            d.draw_line(d.ctx,from.x,from.y,to.x,to.y,.53f,.86f,1.f,.30f*alpha,1.3f*scale);
        }
    }
    // Stable seeds give each mote its own upward motion and scintillation.
    for (unsigned i=1;i<=1050;++i) {
        const float angle=i*2.399963f,r=.51f*std::sqrt(noise(9*i));
        const float x=.5f+r*std::cos(angle),y=.5f+r*std::sin(angle);
        const float t=std::fmod(noise(9*i+1)+motion_*(.18f+.36f*noise(9*i+2)),1.f);
        const float twinkle=.5f+.5f*std::sin(18.f*motion_+noise(9*i+3)*6.28f);
        const float opacity=a*smooth(t*10.f)*smooth((1-t)*3.f)*(.28f+.72f*twinkle);
        auto p=project(x,y,t*(1.4f+noise(9*i+4)));
        const float radius=scale*(.65f+1.25f*noise(9*i+5)+pulse*.65f);
        auto dot=[&](float size,float red,float green,float alpha) {
            d.draw_rect(d.ctx,p.x-size,p.y-size,size*2,size*2,red,green,1.f,alpha*opacity,size);
        };
        dot(radius*3,.2f,.65f,.19f);
        dot(radius,.84f,1.f,1.f);
        if (i%29==0 && twinkle>.7f) {
            const float h=radius*5.f;
            d.draw_line(d.ctx,p.x,p.y-h,p.x,p.y+h,.8f,.95f,1.f,opacity,scale);
            d.draw_line(d.ctx,p.x-h*.6f,p.y,p.x+h*.6f,p.y,.8f,.95f,1.f,opacity,scale);
        }
    }
}
}
