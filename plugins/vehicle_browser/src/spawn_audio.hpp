#pragma once
#include "spawn_effect.hpp"
#include <windows.h>
#include <xaudio2.h>
#include <x3daudio.h>
#include <span>

namespace workshop {
std::span<const BYTE> effectPcm(SpawnEffect effect);

// One mono emitter at the original point of materialization. Navigation
// sounds keep their own voices and never pass through this matrix.
class SpawnAudio {
    X3DAUDIO_HANDLE space_{};
    UINT32 channels_{};
    IXAudio2MasteringVoice* master_{};
    IXAudio2SourceVoice* voice_{};
    SpawnSound source_{};
    bool position(Listener listener);
public:
    ~SpawnAudio();
    bool configure(DWORD mask);
    bool matrix(SpawnSound source, Listener listener, std::span<float> gains) const;
    bool start(IXAudio2* device, IXAudio2MasteringVoice* master);
    bool play(SpawnSound source, Listener listener);
    bool update(Listener listener);
};
}
