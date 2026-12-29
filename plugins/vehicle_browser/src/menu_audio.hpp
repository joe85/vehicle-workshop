#pragma once
#include <cstdint>
#include <filesystem>
#include <vector>

namespace workshop {
// Event identifiers from the installed Pause_Menu_Soundset. The menu
// plays the main UI voice for each event while scripts are suspended.
enum class Cue : uint32_t {
    Silent=0,
    Up=0xDCC558BB, Down=0xABA68430, Left=0x4D99BF9C, Right=0x4C3FE1E7,
    Select=0x45021B6F, Accept=0x5DAFDC72, Back=0x37418674
};
// The PCM buffers live only as long as the private playback device.
struct MenuBank {
    std::vector<int16_t> navigation, select, accept, back;
    bool load(const std::filesystem::path& runner);
    const std::vector<int16_t>& samples(Cue cue) const;
    static float pitch(Cue cue);
    static float level(Cue cue);
};
}
