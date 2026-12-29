#pragma once
#include <vise/game_ui.hpp>
#include <cstddef>
#include <cstring>

namespace workshop {
using GetUI=int(VISE_CALL*)(void*,uint32_t);

// Pause can suppress script ticks. Drive close attempts from the HUD clock.
// Only the script thread can confirm a resume and submit a vehicle.
struct PauseResume {
    uint64_t next{}, deadline{};
    unsigned attempts{};
    bool manual{}, resumed{};

    void begin(uint64_t now) {
        // Let the native router regain focus before asking it to close.
        *this={now+120,now+12000};
    }
    bool expired(uint64_t now) const { return deadline && now>=deadline; }
    bool shouldClose(uint64_t now) {
        if (!deadline || resumed || manual || now<next || expired(now)) return false;
        if (attempts==3) {
            manual=true;
            return false;
        }
        ++attempts;
        next=now+1000;
        return true;
    }
};

// The pinned 0.9.1 GameUI table ends at phone_select_poll. VISE 0.9.10
// appends prompt_stack_snapshot, save_data_reset, phone_app_dot, pause_close.
// Query the sized table so older hosts can still use manual resume.
inline vise_status_t resumeGame(GetUI get) {
    using Close=vise_status_t(VISE_CALL*)(void*);
    constexpr size_t offset=offsetof(vise_gameui_api_v1,phone_select_poll)
        +sizeof(vise_gameui_api_v1::phone_select_poll)+3*sizeof(Close);
    struct { vise_gameui_api_v1 api; std::byte extension[4*sizeof(Close)]; } table{};
    if (!get || !get(&table,sizeof(table)) || table.api.version!=VISE_GAMEUI_API_VERSION ||
        table.api.size<offset+sizeof(Close) || !table.api.ctx) return VISE_ERR_NOT_SUPPORTED;
    Close close{};
    std::memcpy(&close,reinterpret_cast<const std::byte*>(&table)+offset,sizeof(close));
    return close ? close(table.api.ctx) : VISE_ERR_NOT_SUPPORTED;
}
}
