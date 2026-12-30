#pragma once
#include "collection.hpp"
#include "menu_audio.hpp"
#include "spawn_effect.hpp"
#include <condition_variable>
#include <mutex>
#include <optional>
#include <thread>
#include <atomic>

namespace workshop {
// One pending request, one completed result. An empty model requests discovery.
class Worker {
public:
    explicit Worker(Sources sources);
    ~Worker();
    void request(std::string model, Angle angle = Angle::Quarter);
    void save(Models favorites);
    void save(RimChoices worn);
    bool saveFailed();
    void cancel();
    void play(Cue cue);
    void listen(Listener listener, std::optional<SpawnSound> start);
    bool effectPlaying() const { return effectPlaying_.load(); }
    enum class AudioStatus { Idle, Playing, Unavailable };
    AudioStatus audioStatus() const { return audioStatus_.load(); }
    std::optional<Catalog> takeCatalog();
    std::optional<Image> takeImage();

private:
    void run();
    Sources sources_;
    std::mutex mutex_;
    std::condition_variable ready_;
    bool stop_ = false;
    std::atomic<AudioStatus> audioStatus_{AudioStatus::Idle};
    Cue cue_{Cue::Silent};
    std::atomic<bool> effectPlaying_{};
    std::optional<Listener> listener_;
    std::optional<SpawnSound> start_;
    uint64_t generation_ = 0;
    std::optional<std::string> pending_;
    Angle angle_{};
    std::optional<Catalog> catalog_;
    std::optional<Models> save_;
    std::optional<RimChoices> saveRims_;
    bool saveFailed_{};
    std::optional<Image> image_;
    std::thread thread_;
};
}
