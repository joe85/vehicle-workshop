#include "spawn_audio.hpp"
#include <array>
#include <bit>
#include <cmath>
#include <cstring>

extern "C" IMAGE_DOS_HEADER __ImageBase;

namespace workshop {
std::span<const BYTE> effectPcm(SpawnEffect effect) {
    // These bundled WAVs have a canonical 44-byte PCM header. The module
    // owns the immutable samples until after the worker destroys its voice.
    const int id=effect==SpawnEffect::Lightning ? 101 : effect==SpawnEffect::Transporter ? 102 : 0;
    if (!id) return {};
    auto module=reinterpret_cast<HMODULE>(&__ImageBase);
    auto resource=FindResourceW(module,MAKEINTRESOURCEW(id),RT_RCDATA);
    if (!resource) return {};
    const DWORD bytes=SizeofResource(module,resource);
    auto p=static_cast<const BYTE*>(LockResource(LoadResource(module,resource)));
    if (!p || bytes<=44 || bytes%2 || std::memcmp(p,"RIFF",4) ||
        std::memcmp(p+8,"WAVEfmt ",8) || std::memcmp(p+36,"data",4)) return {};
    const WAVEFORMATEX format{WAVE_FORMAT_PCM,1,48000,96000,2,16,0};
    DWORD fmtSize{},dataSize{};
    std::memcpy(&fmtSize,p+16,4);
    std::memcpy(&dataSize,p+40,4);
    if (fmtSize!=16 || std::memcmp(p+20,&format,16) || dataSize!=bytes-44) return {};
    return {p+44,dataSize};
}

SpawnAudio::~SpawnAudio() {
    if (voice_) voice_->DestroyVoice();
}

bool SpawnAudio::configure(DWORD mask) {
    channels_=std::popcount(mask);
    return channels_ && channels_<=XAUDIO2_MAX_AUDIO_CHANNELS &&
        SUCCEEDED(X3DAudioInitialize(mask,X3DAUDIO_SPEED_OF_SOUND,space_));
}

bool SpawnAudio::matrix(SpawnSound source, Listener camera, std::span<float> gains) const {
    auto finite=[](vise::Vec3 v) {
        return std::isfinite(v.x) && std::isfinite(v.y) && std::isfinite(v.z);
    };
    if (!channels_ || gains.size()!=channels_ || !finite(camera.position) ||
        !finite(camera.rotation) || !finite(source.origin)) return false;

    // Game axes are right, forward, up. X3DAudio expects right, up, forward.
    // Camera rotation order 2 is in radians.
    auto axes=[](vise::Vec3 v) { return X3DAUDIO_VECTOR{v.x,v.z,v.y}; };
    const float s=std::sin(camera.rotation.z), c=std::cos(camera.rotation.z);
    const float up=std::sin(camera.rotation.x), flat=std::cos(camera.rotation.x);
    const float sr=std::sin(camera.rotation.y), cr=std::cos(camera.rotation.y);
    X3DAUDIO_LISTENER listener{};
    listener.Position=axes(camera.position);
    listener.OrientFront={-s*flat,up,c*flat};
    listener.OrientTop={s*up*cr+c*sr,flat*cr,-c*up*cr+s*sr};

    X3DAUDIO_EMITTER emitter{};
    emitter.Position=axes(source.origin);
    emitter.ChannelCount=1;
    emitter.InnerRadius=2.f;
    emitter.CurveDistanceScaler=source.effect==SpawnEffect::Lightning ? 12.f : 9.f;
    X3DAUDIO_DSP_SETTINGS dsp{};
    dsp.SrcChannelCount=1;
    dsp.DstChannelCount=channels_;
    dsp.pMatrixCoefficients=gains.data();
    X3DAudioCalculate(space_,&listener,&emitter,X3DAUDIO_CALCULATE_MATRIX,&dsp);
    return true;
}

bool SpawnAudio::start(IXAudio2* device, IXAudio2MasteringVoice* master) {
    DWORD mask{};
    if (FAILED(master->GetChannelMask(&mask)) || !configure(mask)) return false;
    master_=master;
    WAVEFORMATEX format{WAVE_FORMAT_PCM,1,48000,96000,2,16,0};
    return SUCCEEDED(device->CreateSourceVoice(&voice_,&format));
}

bool SpawnAudio::update(Listener listener) {
    if (!voice_) return false;
    XAUDIO2_VOICE_STATE state{};
    voice_->GetState(&state,XAUDIO2_VOICE_NOSAMPLESPLAYED);
    if (!state.BuffersQueued) return false;
    return position(listener);
}

bool SpawnAudio::position(Listener listener) {
    std::array<float,XAUDIO2_MAX_AUDIO_CHANNELS> gains{};
    return matrix(source_,listener,{gains.data(),channels_}) &&
        SUCCEEDED(voice_->SetOutputMatrix(master_,1,channels_,gains.data()));
}

bool SpawnAudio::play(SpawnSound source, Listener listener) {
    const auto pcm=effectPcm(source.effect);
    if (!voice_ || pcm.empty()) return false;
    voice_->Stop();
    voice_->FlushSourceBuffers();
    source_=source;
    if (!position(listener)) return false;
    XAUDIO2_BUFFER buffer{};
    buffer.AudioBytes=UINT32(pcm.size());
    buffer.pAudioData=pcm.data();
    buffer.Flags=XAUDIO2_END_OF_STREAM;
    voice_->SetVolume(source.effect==SpawnEffect::Lightning ? .78f : .56f);
    return SUCCEEDED(voice_->SubmitSourceBuffer(&buffer)) && SUCCEEDED(voice_->Start());
}
}
