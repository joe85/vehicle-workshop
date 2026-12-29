#include "controller.hpp"
#include <windows.h>
#include <Xinput.h>
#include <hid_gamepad.hpp>
#include <array>
#include <bit>
#include <cstdlib>

namespace workshop {
namespace {
template<class T> T resolve(HMODULE module, const char* name) {
    return std::bit_cast<T>(GetProcAddress(module,name));
}

// SDL3 has a stable C ABI. Use only the game host's loaded DLL, so the
// plugin has no SDL dependency on runners that use XInput exclusively.
struct Sdl {
    HMODULE module{};
    uint32_t* (*list)(int*){};
    void* (*lookup)(uint32_t){};
    void* (*open)(uint32_t){};
    void (*close)(void*){};
    bool (*button)(void*,int){};
    int16_t (*axis)(void*,int){};
    int (*type)(void*){};
    void (*freeList)(void*){};

    void bind(HMODULE m) {
        module=m;
        list=resolve<decltype(list)>(m,"SDL_GetGamepads");
        lookup=resolve<decltype(lookup)>(m,"SDL_GetGamepadFromID");
        open=resolve<decltype(open)>(m,"SDL_OpenGamepad");
        close=resolve<decltype(close)>(m,"SDL_CloseGamepad");
        button=resolve<decltype(button)>(m,"SDL_GetGamepadButton");
        axis=resolve<decltype(axis)>(m,"SDL_GetGamepadAxis");
        type=resolve<decltype(type)>(m,"SDL_GetGamepadType");
        freeList=resolve<decltype(freeList)>(m,"SDL_free");
    }
};

WORD stick(int x,int y) {
    // Pick one dominant axis per sample so diagonals cannot enter a grid
    // and move rows at the same time. Positive y here means down.
    if (std::abs(x)>std::abs(y)) {
        if (std::abs(x)>16000) return x>0?XINPUT_GAMEPAD_DPAD_RIGHT:XINPUT_GAMEPAD_DPAD_LEFT;
    } else if (std::abs(y)>16000) {
        return y>0?XINPUT_GAMEPAD_DPAD_DOWN:XINPUT_GAMEPAD_DPAD_UP;
    }
    return 0;
}

void sampleSdl(PadState& state) {
    const auto module=GetModuleHandleW(L"SDL3.dll");
    if (!module) return;
    static Sdl api;
    if (api.module!=module) api.bind(module);
    if (!api.list || !api.lookup || !api.button || !api.freeList) return;
    // SDL_GamepadButton order: south, east, west, north, back, guide, start,
    // sticks, shoulders, then D-pad. Never consume the game's event queue.
    constexpr WORD mapping[]={
        XINPUT_GAMEPAD_A,XINPUT_GAMEPAD_B,XINPUT_GAMEPAD_X,XINPUT_GAMEPAD_Y,
        XINPUT_GAMEPAD_BACK,0,0,0,0,
        XINPUT_GAMEPAD_LEFT_SHOULDER,XINPUT_GAMEPAD_RIGHT_SHOULDER,
        XINPUT_GAMEPAD_DPAD_UP,XINPUT_GAMEPAD_DPAD_DOWN,
        XINPUT_GAMEPAD_DPAD_LEFT,XINPUT_GAMEPAD_DPAD_RIGHT
    };
    int count{};
    auto ids=api.list(&count);
    if (!ids) return;
    for (int i=0;i<count;++i) {
        void* device=api.lookup(ids[i]);
        const bool borrowed=device!=nullptr;
        if (!borrowed && api.open && api.close) device=api.open(ids[i]);
        if (!device) continue;
        state.sdl=true;
        if (api.type) {
            const int kind=api.type(device);
            if (kind>=4 && kind<=6) state.sony=true;
        }
        for (int j=0;j<int(std::size(mapping));++j)
            if (mapping[j] && api.button(device,j)) state.buttons|=mapping[j];
        if (api.axis) state.buttons|=stick(api.axis(device,0),api.axis(device,1));
        if (!borrowed) api.close(device);
    }
    api.freeList(ids);
}

void sampleXInput(PadState& state) {
    using Read=DWORD (WINAPI*)(DWORD,XINPUT_STATE*);
    auto module=GetModuleHandleW(L"xinput1_4.dll");
    if (!module) module=GetModuleHandleW(L"xinput9_1_0.dll");
    if (!module) return;
    auto read=resolve<Read>(module,"vise_xinput_get_raw_state");
    if (!read) read=resolve<Read>(module,"XInputGetState");
    if (!read) return;
    static std::array<uint64_t,XUSER_MAX_COUNT> retry{};
    const auto now=GetTickCount64();
    for (DWORD i=0;i<XUSER_MAX_COUNT;++i) {
        if (now<retry[i]) continue;
        XINPUT_STATE xi{};
        if (read(i,&xi)!=ERROR_SUCCESS) {
            retry[i]=now+2000;
            continue;
        }
        state.xinput=true;
        state.buttons|=xi.Gamepad.wButtons;
        state.buttons|=stick(xi.Gamepad.sThumbLX,-int(xi.Gamepad.sThumbLY));
    }
}
}

void CloseHid::operator()(vise_menu::HidGamepadPoller* reader) const { delete reader; }
HidReader openHid() { return HidReader(new vise_menu::HidGamepadPoller); }

uint16_t sonyButtons(const vise_menu::GamepadSnapshot& snapshot) {
    using namespace vise_menu;
    static constexpr struct { uint32_t bit; WORD mask; } mapping[]={
        {kPadBtnCross,XINPUT_GAMEPAD_A}, {kPadBtnCircle,XINPUT_GAMEPAD_B},
        {kPadBtnSquare,XINPUT_GAMEPAD_X}, {kPadBtnTriangle,XINPUT_GAMEPAD_Y},
        {kPadBtnCreate,XINPUT_GAMEPAD_BACK}, {kPadBtnL1,XINPUT_GAMEPAD_LEFT_SHOULDER},
        {kPadBtnR1,XINPUT_GAMEPAD_RIGHT_SHOULDER}, {kPadBtnDpadUp,XINPUT_GAMEPAD_DPAD_UP},
        {kPadBtnDpadDown,XINPUT_GAMEPAD_DPAD_DOWN}, {kPadBtnDpadLeft,XINPUT_GAMEPAD_DPAD_LEFT},
        {kPadBtnDpadRight,XINPUT_GAMEPAD_DPAD_RIGHT}
    };
    WORD buttons=stick(int(snapshot.left_x*32767),-int(snapshot.left_y*32767));
    for (auto b : mapping) if (snapshot.buttons & b.bit) buttons|=b.mask;
    return buttons;
}

PadState readControllers(vise_menu::HidGamepadPoller* hid) {
    PadState state{};
    sampleSdl(state);
    sampleXInput(state);
    // The runner can receive a Bluetooth DualSense directly without
    // publishing the device to either SDL or XInput.
    if (hid && !state.sony) {
        vise_menu::GamepadSnapshot snapshot;
        if (hid->poll(GetTickCount64(),snapshot)) {
            state.hid=state.sony=true;
            state.buttons|=sonyButtons(snapshot);
        }
    }
    return state;
}
}
