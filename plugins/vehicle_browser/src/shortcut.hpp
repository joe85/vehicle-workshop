#pragma once
#include <windows.h>
#include <Xinput.h>
#include <bit>

namespace workshop {
// VISE's extension table doesn't expose the secondary button or focused row.
// Only accept a new X press after sampling it released on the Workshop page.
class SpawnShortcut {
    bool armed_ = false;
    using ReadPad = DWORD (WINAPI*)(DWORD, XINPUT_STATE*);

    static bool pressed() {
        if (GetAsyncKeyState('X') & 0x8000) return true;
        // Read through the same XInput proxy as vise-menu. Ordinary XInput
        // may have menu buttons masked while the trainer has focus.
        const auto module = GetModuleHandleW(L"xinput1_4.dll");
        if (!module) return false;
        auto read = std::bit_cast<ReadPad>(GetProcAddress(module, "vise_xinput_get_raw_state"));
        if (!read) read = std::bit_cast<ReadPad>(GetProcAddress(module, "XInputGetState"));
        if (!read) return false;
        XINPUT_STATE state{};
        for (DWORD slot = 0; slot < XUSER_MAX_COUNT; ++slot) {
            if (read(slot, &state) == ERROR_SUCCESS)
                return (state.Gamepad.wButtons & XINPUT_GAMEPAD_X) != 0;
        }
        return false;
    }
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
        return sample(active, active && pressed());
    }
};
}
