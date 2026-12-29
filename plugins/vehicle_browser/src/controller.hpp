#pragma once
#include <cstdint>
#include <memory>
namespace vise_menu { class HidGamepadPoller; struct GamepadSnapshot; }

namespace workshop {
// A single snapshot in XInput button layout. SDL's physical button positions
// match that layout even when Windows exposes a DualSense only as a HID device.
struct PadState {
    uint16_t buttons{};
    bool sdl{}, xinput{}, sony{}, hid{};
};

uint16_t sonyButtons(const vise_menu::GamepadSnapshot& snapshot);
PadState readControllers(vise_menu::HidGamepadPoller* hid=nullptr);

struct CloseHid {
    void operator()(vise_menu::HidGamepadPoller*) const;
};
using HidReader=std::unique_ptr<vise_menu::HidGamepadPoller,CloseHid>;
HidReader openHid();
}
