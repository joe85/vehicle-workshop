#include "worker.hpp"
#include "spawn_audio.hpp"
#include <windows.h>
#include <objbase.h>
#include <xaudio2.h>
#include <array>
#include <roapi.h>
#include <utility>

namespace workshop {
Worker::Worker(Sources sources) : sources_(std::move(sources)), thread_([this]{ run(); }) {}

Worker::~Worker() {
    {
        std::lock_guard lock(mutex_);
        stop_ = true;
    }
    ready_.notify_one();
    thread_.join();
}

void Worker::play(Cue cue) {
    if (cue==Cue::Silent) return;
    std::lock_guard lock(mutex_);
    cue_=cue;
    ready_.notify_one();
}

void Worker::listen(Listener listener, std::optional<SpawnSound> start) {
    std::lock_guard lock(mutex_);
    // Coalesce camera movement without losing a strike while the worker is busy.
    listener_=listener;
    if (start) {
        effectPlaying_=false;
        start_=start;
    }
    ready_.notify_one();
}

void Worker::save(Models favorites) {
    std::lock_guard lock(mutex_);
    save_ = std::move(favorites);
    ready_.notify_one();
}

void Worker::save(RimChoices worn) {
    std::lock_guard lock(mutex_);
    saveRims_ = std::move(worn);
    ready_.notify_one();
}

bool Worker::saveFailed() {
    std::lock_guard lock(mutex_);
    return saveFailed_;
}

void Worker::request(std::string model, Angle angle) {
    std::lock_guard lock(mutex_);
    ++generation_;
    image_.reset();
    pending_ = std::move(model);
    angle_ = angle;
    ready_.notify_one();
}

void Worker::cancel() {
    std::lock_guard lock(mutex_);
    ++generation_;
    image_.reset();
    pending_.reset();
}

std::optional<Catalog> Worker::takeCatalog() {
    std::lock_guard lock(mutex_);
    return std::exchange(catalog_, {});
}

std::optional<Image> Worker::takeImage() {
    std::lock_guard lock(mutex_);
    return std::exchange(image_, {});
}

namespace {
// Menu scripts are suspended in Pause. Play the installed game's UI effects
// on the worker, with independent voices so one click cannot delay the next.
class Audio {
    MenuBank bank_;
    IXAudio2* device_{};
    IXAudio2MasteringVoice* master_{};
    std::array<IXAudio2SourceVoice*,4> voices_{};
public:
    std::optional<SpawnAudio> effects;
    ~Audio() {
        effects.reset();
        for (auto voice : voices_) if (voice) voice->DestroyVoice();
        if (master_) master_->DestroyVoice();
        if (device_) device_->Release();
    }
    bool start(const fs::path& runner) {
        if (FAILED(XAudio2Create(&device_))
            || FAILED(device_->CreateMasteringVoice(&master_))) return false;
        if (!effects.emplace().start(device_,master_)) effects.reset();
        if (!bank_.load(runner)) return effects.has_value();
        WAVEFORMATEX format{WAVE_FORMAT_PCM,1,48000,96000,2,16,0};
        for (auto& voice : voices_)
            if (FAILED(device_->CreateSourceVoice(&voice,&format)) || FAILED(voice->Start()))
                return false;
        return true;
    }
    bool hasMenu() const { return voices_[0]!=nullptr; }
    bool play(Cue cue) {
        const auto& pcm=bank_.samples(cue);
        if (!voices_[0] || pcm.empty()) return false;
        for (auto voice : voices_) {
            XAUDIO2_VOICE_STATE state{};
            voice->GetState(&state,XAUDIO2_VOICE_NOSAMPLESPLAYED);
            if (state.BuffersQueued) continue;
            XAUDIO2_BUFFER buffer{};
            buffer.AudioBytes=UINT32(pcm.size()*sizeof(int16_t));
            buffer.pAudioData=reinterpret_cast<const BYTE*>(pcm.data());
            buffer.Flags=XAUDIO2_END_OF_STREAM;
            voice->SetFrequencyRatio(MenuBank::pitch(cue));
            voice->SetVolume(MenuBank::level(cue));
            return SUCCEEDED(voice->SubmitSourceBuffer(&buffer));
        }
        return false;
    }
};
}

void Worker::run() {
    const auto com = RoInitialize(RO_INIT_MULTITHREADED);
    std::optional<Audio> audio;
    bool triedAudio=false;
    for (;;) {
        std::unique_lock lock(mutex_);
        ready_.wait(lock, [this]{ return stop_ || pending_ || save_ || saveRims_ || listener_ || cue_!=Cue::Silent; });
        if (!stop_ && (listener_ || cue_!=Cue::Silent)) {
            const auto listener=std::exchange(listener_,{});
            const auto start=std::exchange(start_,{});
            const auto cue=std::exchange(cue_,Cue::Silent);
            lock.unlock();
            if (!triedAudio && SUCCEEDED(com)) {
                triedAudio=true;
                try { if (!audio.emplace().start(sources_.runner)) audio.reset(); }
                catch (...) { audio.reset(); }
            }
            if (listener && audio && audio->effects) {
                if (start) effectPlaying_=audio->effects->play(*start,*listener);
                else if (effectPlaying_) effectPlaying_=audio->effects->update(*listener);
            }
            if (cue!=Cue::Silent) {
                if (!audio || !audio->hasMenu()) audioStatus_=AudioStatus::Unavailable;
                else if (audio->play(cue)) audioStatus_=AudioStatus::Playing;
            }
            continue;
        }
        if (save_) {
            auto favorites = std::move(*save_);
            save_.reset();
            lock.unlock();
            bool saved = false;
            try { saved = saveFavorites(sources_, favorites); } catch (...) {}
            lock.lock();
            saveFailed_ = !saved;
            continue;
        }
        if (saveRims_) {
            const auto worn = std::move(*saveRims_);
            saveRims_.reset();
            lock.unlock();
            try { saveRims(sources_, worn); } catch (...) {}
            continue;
        }
        if (stop_) break;
        auto model = std::move(*pending_);
        pending_.reset();
        const auto generation = generation_;
        const auto angle = angle_;
        lock.unlock();

        Catalog cars;
        Image image;
        try {
            if (model.empty()) cars = catalog(sources_);
            else if (SUCCEEDED(com)) image = preview(sources_, model, angle);
        } catch (...) {
            // An unreadable collection or image has an empty result.
        }
        lock.lock();
        if (generation != generation_) continue;
        if (model.empty()) catalog_ = std::move(cars);
        else image_ = std::move(image);
    }
    audio.reset();
    if (SUCCEEDED(com)) RoUninitialize();
}
}
