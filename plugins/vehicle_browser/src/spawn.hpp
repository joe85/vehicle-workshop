#pragma once
#include "transporter.hpp"
#include "spawn_effect.hpp"
#include "lightning.hpp"
#include <chrono>
#include <optional>
#include <utility>
#include <string>
#include <vector>
#include <unordered_set>

namespace workshop {
// Only request() is called from menu input. All game calls run from tick().
class Spawn {
    enum class Phase { Idle, Queued, Loading, Holding, Creating, Submitted, Notice };
    Phase phase_ = Phase::Idle;
    double elapsed_{};
    uint64_t model_{};
    uint32_t livery_{};
    vise::NativeHandle player_{};
    bool watching_{}, inside_{}, settle_{}, placed_{}, faded_{}, hidden_{};
    SpawnEffect effect_=SpawnEffect::Instant;
    std::optional<SpawnSound> sound_;
    Lightning lightning_;
    Transporter transporter_;
    vise::NativeHandle matched_{};
    struct AccessCheck {
        vise::NativeHandle vehicle, player;
        uint64_t model;
        double age{}, nextPoll{.25};
        int unlocks{};
        size_t trackerStage{};
        bool started{};
    };
    std::vector<AccessCheck> access_;
    void checkAccess(const vise_host_api_v1* host, double seconds);
    float heading_{};
    double started_{-1}, detailAt_{-1}, revealAt_{-1};
    void restoreAppearance(const vise_host_api_v1* host);
    vise::Vec3 spawnPoint_{};
    std::vector<vise::NativeHandle> existing_;
    vise::NativeHandle boarding_{};
    double nextScan_{};
    void finalizeVehicle(const vise_host_api_v1* host);
    std::string id_, status_;
#ifdef WORKSHOP_RESPAWN_TRACE
    // VISE returns queue acceptance, not the new vehicle handle.
    std::unordered_set<uint64_t> accepted_;
    std::chrono::steady_clock::time_point deadline_{};
    int countdown_{};
    void trace(const vise_host_api_v1* host, std::string_view event) const;
#endif

    void finish(const vise_host_api_v1* host, const char* message);
public:
    bool request(const std::string& id, bool inside, SpawnEffect effect=SpawnEffect::Instant, uint32_t livery=0);
    void draw(const vise_draw_api_v1& draw) const { if (effect_==SpawnEffect::Transporter) transporter_.draw(draw); }
    void tick(const vise_host_api_v1* host, double seconds);
    std::optional<SpawnSound> takeSound() { return std::exchange(sound_,{}); }
    const std::string& status() const { return status_; }
    bool notice() const { return phase_ == Phase::Notice; }
    bool submitted() const { return phase_ == Phase::Submitted; }
    const std::string& modelId() const { return id_; }
};
}
