#include "menu_audio.hpp"
#include <windows.h>
#include <shellapi.h>
#include <array>
#include <cstring>
#include <fstream>
#include <algorithm>

// VISE exposes its Windows Media Foundation packet decoder only within this
// translation unit. Use it directly with AWC packets, without an Ogg file.
#include <opus_audio.cpp>

namespace workshop {
namespace fs=std::filesystem;


namespace {
// 1.0.2.1 Pause_Menu_Soundset (0xA20024D0). Resolve only its four
// mono UI effects in the mounted game's uncompressed wave pack.
// No export, generated bank, or access to the soundtrack.
constexpr uint64_t base=10646888448ull;
constexpr unsigned count=503;
using Header=std::array<unsigned char,20874>;

template<class T> T field(const unsigned char* p) {
    T value{};
    std::memcpy(&value,p,sizeof(value));
    return value;
}
bool read(std::ifstream& file, uint32_t offset, auto& data) {
    return bool(file.seekg(base+offset).read(reinterpret_cast<char*>(data.data()),data.size()));
}

bool loadTrack(std::ifstream& file, const Header& header, unsigned index,
               uint32_t id, uint32_t wave, std::vector<int16_t>& samples) {
    const auto h=header.data();
    const auto info=field<uint32_t>(h+20+6*count+4*index);
    if ((info&0x1fffffff)!=(id&0x1fffffff) || field<uint32_t>(h+20+2*count+4*index)!=wave)
        return false;
    const auto first=field<uint16_t>(h+16+2*index);
    const auto entries=info>>29;
    const auto start=20+10*count+8*first;
    if (start+8*entries>header.size()) return false;
    uint32_t format{}, audio{};
    for (unsigned i=0;i<entries;++i) {
        const auto tag=field<uint64_t>(h+start+8*i);
        const auto offset=uint32_t(tag&0xfffffff), size=uint32_t(tag>>28&0xfffffff);
        if (offset<header.size() || offset+size>5*1024*1024) return false;
        if (tag>>56==0x76 && size==32) format=offset;
        if (tag>>56==0x55 && size==2048) audio=offset;
    }
    std::array<unsigned char,32> fmt{};
    std::array<unsigned char,2048> packet{};
    if (!format || !audio || !read(file,format,fmt) || !read(file,audio,packet)
        || field<uint16_t>(fmt.data()+8)!=48000) return false;
    const auto length=field<uint32_t>(fmt.data());
    if (!length || length>32768) return false;
    if (fmt[28]!=11 || fmt[29]!=1) return false;
    vise::luau::OggOpusStream stream;
    stream.channels=1;
    stream.samples=length;
    // The bank starts each effect with two 20 ms priming packets.
    stream.pre_skip=1920;
    stream.head={'O','p','u','s','H','e','a','d',1,1,uint8_t(stream.pre_skip),uint8_t(stream.pre_skip>>8),0x80,0xbb,0,0,0,0,0};
    for (size_t pos=0;pos+2<=packet.size();) {
        const auto n=field<uint16_t>(packet.data()+pos);
        pos+=2;
        if (!n) break;
        if (pos+n>packet.size() || !vise::luau::opus_packet_samples({packet.data()+pos,n})) return false;
        stream.sizes.push_back(n);
        stream.bytes.insert(stream.bytes.end(),packet.data()+pos,packet.data()+pos+n);
        pos+=n;
    }
    if (stream.sizes.empty()) return false;
    auto pcm=vise::luau::decode(stream);
    if (!pcm || pcm->size()!=length) return false;
    samples=std::move(*pcm);
    return true;
}

fs::path audioPath(const fs::path& runner) {
    std::wstring dir(32768,L'\0');
    if (auto n=GetEnvironmentVariableW(L"LARP_GAME_DIR",dir.data(),DWORD(dir.size())); n && n<dir.size()) {
        dir.resize(n);
        if (fs::path(dir).is_absolute()) return fs::path(dir)/"audio.rpf";
    }
    int countArgs{};
    auto args=CommandLineToArgvW(GetCommandLineW(),&countArgs);
    fs::path root=runner;
    if (args) {
        for (int i=1;i<countArgs;i++) {
            fs::path path=args[i];
            if (path.is_absolute() && path.filename()==L"game_scarlett_master.exe")
                root=path.parent_path();
        }
        LocalFree(args);
    }
    return root/"audio.rpf";
}
}

bool MenuBank::load(const fs::path& runner) {
    std::ifstream file(audioPath(runner),std::ios::binary|std::ios::ate);
    Header header{};
    if (!file || file.tellg()!=28543454672ll || !read(file,0,header)
        || field<uint32_t>(header.data())!=0x54414441 || field<uint32_t>(header.data()+4)!=0xff210001
        || field<uint32_t>(header.data()+8)!=count || field<uint32_t>(header.data()+12)!=header.size())
        return false;
    return loadTrack(file,header,180,0x6bca6f86,0xc7a421c1,navigation)
        && loadTrack(file,header,96,0x86677daf,0x8bfa5817,select)
        && loadTrack(file,header,478,0x1e21ad69,0x4d22f500,accept)
        && loadTrack(file,header,306,0x72ff534e,0xbd623cfb,back);
}

const std::vector<int16_t>& MenuBank::samples(Cue cue) const {
    switch (cue) {
    case Cue::Select: return select;
    case Cue::Accept: return accept;
    case Cue::Back: return back;
    case Cue::Silent: { static const std::vector<int16_t> empty; return empty; }
    default: return navigation;
    }
}

// nav_up and nav_down share a +600-cent variant of the horizontal effect.
float MenuBank::pitch(Cue cue) { return cue==Cue::Up || cue==Cue::Down ? 1.41421356f : 1.f; }
float MenuBank::level(Cue cue) {
    // Match relative loudness without the title's bus gain. The navigation
    // source peaks below -40 dBFS while Accept peaks near -5 dBFS.
    switch (cue) {
    case Cue::Up: case Cue::Down: return 11.2f;
    case Cue::Left: case Cue::Right: return 10.f;
    case Cue::Accept: return .34f;
    case Cue::Back: return .794f;
    default: return 1.f;
    }
}
}
