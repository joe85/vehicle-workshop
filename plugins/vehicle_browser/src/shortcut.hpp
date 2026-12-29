#pragma once
#include <windows.h>
#include <Xinput.h>
#include <bit>

namespace workshop {
inline WORD padButtons() {
    using ReadPad = DWORD (WINAPI*)(DWORD, XINPUT_STATE*);
    // Ordinary XInput may have menu buttons masked while the trainer has focus.
    const auto module = GetModuleHandleW(L"xinput1_4.dll");
    if (!module) return 0;
    auto read = std::bit_cast<ReadPad>(GetProcAddress(module, "vise_xinput_get_raw_state"));
    if (!read) read = std::bit_cast<ReadPad>(GetProcAddress(module, "XInputGetState"));
    if (!read) return 0;
    XINPUT_STATE state{};
    for (DWORD slot = 0; slot < XUSER_MAX_COUNT; ++slot) {
        if (read(slot, &state) == ERROR_SUCCESS) return state.Gamepad.wButtons;
    }
    return 0;
}

// Only accept a new X press after sampling it released on the Workshop page.
class SpawnShortcut {
    bool armed_ = false;
public:
    bool sample(bool active, bool down) {
        const bool trigger = active && armed_ && down;
        armed_ = active && !down;
        return trigger;
    }

    bool poll(bool workshop) {
        DWORD process{};
        if (workshop) GetWindowThreadProcessId(GetForegroundWindow(), &process);
        const bool active = workshop && process == GetCurrentProcessId()
            && !(GetAsyncKeyState(VK_CONTROL) & 0x8000) && !(GetAsyncKeyState(VK_MENU) & 0x8000);
        return sample(active, active && ((GetAsyncKeyState('X') & 0x8000) || (padButtons() & XINPUT_GAMEPAD_X)));
    }
};
}
