#pragma once
#include <vise.hpp>
#include <array>
#include "world_transporter.hpp"

namespace workshop {
// Game calls stay on the script tick. The HUD consumes only projected points.
class Transporter {
    struct Point { float x{}, y{}; };
    std::array<Point,8> corners_{};
    WorldTransporter models_{};
    bool world_{}, visible_{};
    float width_{}, length_{}, bottom_{}, height_{}, age_{}, motion_{}, strength_{};
    vise::Vec3 center_{};
    float heading_{};
public:
    // Animation seconds per real second. Keep streaming and settling in real time.
    static constexpr float rate=1.18f;
    static constexpr float charge=1.15f, fade=1.15f, decay=1.80f;
    void start(const vise_host_api_v1* host, uint64_t model, vise::Vec3 pos, float heading);
    void update(const vise_host_api_v1* host, float age, float dt);
    void stop(const vise_host_api_v1* host);
    void draw(const vise_draw_api_v1& draw) const;
};
}
