#pragma once
#include <vise.hpp>
#include <chrono>
#include <string>
#include <unordered_set>

namespace workshop {
// Only request() is called from menu input. All game calls run from tick().
class Spawn {
    enum class Phase { Idle, Queued, Loading, Holding, Creating, Submitted, Notice };
    Phase phase_ = Phase::Idle;
    double elapsed_{};
    uint64_t model_{};
    vise::NativeHandle player_{};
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
    void request(const std::string& id);
    void tick(const vise_host_api_v1* host, double seconds);
    const std::string& status() const { return status_; }
};
}
