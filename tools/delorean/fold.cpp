// Private 1.0.2.1 DeLorean wheel animation, using VISE's four-wheel stance controller.
#include <vise_game.hpp>
#include "vehicle_handling.hpp"
#include <atomic>

namespace {
vise::Host api{nullptr};
vise_handle_t tick{}, subscription{};
std::atomic<bool> active{};
std::uintptr_t titleBase{};
vise_menu::VehicleStanceController rig;
float progress{};
double lease{};
double checkIn{};
bool warned{};
bool menuOpen{};
double menuRefresh{};

void VISE_CALL signalFlight(void*, vise_str_view_t, vise_str_view_t) {
    active.store(true);
}

void VISE_CALL update(void*, double dt) {
    using namespace vise_menu;
    // Luau sees raw pad input even while the trainer owns navigation.
    // Repeat while open so a reloaded script also picks up the state.
    const bool open = api.is_menu_open();
    menuRefresh -= dt;
    if (open != menuOpen || (open && menuRefresh <= 0)) {
        (void)api.emit_event("dmc:menu", open ? "true" : "false");
        menuOpen = open;
        menuRefresh = .15;
    }
    if (active.exchange(false)) lease = .25;
    else lease -= dt;
    if (lease <= 0 && !rig.has_binding() && progress==0) return;
    const vise::game::NativeInvoker inv(api);
    if (!inv.ready()) return;
    auto ops = scarlett::vehicle_stance_backend_ops();
    auto car = vise::game::Player::local(inv).current_vehicle();
    const bool dmc = car.valid() && car.exists() && car.model_hash()==vise::game::model_hash64("dmc12_gta5");
    if (rig.has_binding() && (!dmc || car.handle()!=rig.bound_handle())) {
        (void)rig.restore_stock(ops);
        rig.clear_binding();
        progress = 0;
    }
    if (!dmc) return;
    const float previous = progress;
    progress = std::clamp(progress + float(std::min(dt,.08)) * (lease>0 ? 1.15f : -1.65f), 0.f, 1.f);
    // Animate every tick. Once folded the rig holds its pose without writes.
    // Retry promptly on failure and always run the first deployment tick.
    checkIn -= dt;
    if (progress==1 && previous==1 && checkIn>0) return;
    checkIn = 5.0;
    const float fold = progress*progress*(3.f-2.f*progress);
    VehicleHandlingTuning t{};
    t.front_camber_deg = t.rear_camber_deg = fold*90.f;
    t.front_track_mm = t.rear_track_mm = -int(120*fold);
    const auto result = progress==0 ? rig.restore_stock(ops) : rig.apply(car.handle(),t,ops);
    if (result!=StanceApplyResult::Applied && result!=StanceApplyResult::NoChange) {
        checkIn = .25;
        if (!warned) api.log(VISE_LOG_WARN,stance_apply_result_label(result));
        warned = true;
    } else if (progress!=previous && (progress==1 || progress==0)) {
        api.log(VISE_LOG_INFO,progress==1 ? "[DMC] wheels folded" : "[DMC] wheels restored");
    }
}
}

// The host supplies the title identity. Only enable VISE's verified stance backend on this build.
namespace vise_menu::scarlett {
std::uintptr_t game_image_base() noexcept { return titleBase; }
}

VISE_PLUGIN_ENTRY(const vise_host_api_v1* host, vise_plugin_info_v1* info) {
    api = vise::Host(host);
    if (api.check()!=VISE_OK) return VISE_ERR_NOT_SUPPORTED;
    vise_target_image_info_v1 title{sizeof(title)};
    if (api.target_image(&title)!=VISE_OK || title.image_size!=0x0B06D000u ||
        title.coff_timestamp!=0x6AF783D4u || !title.base_address) return VISE_ERR_NOT_SUPPORTED;
    titleBase = title.base_address;
    if (auto r=vise::fill_info(info,"dmc-fold","0.2.1","Workshop"); r!=VISE_OK) return r;
    if (auto r=api.subscribe_event("dmc:flight",signalFlight,nullptr,&subscription); r!=VISE_OK) return r;
    auto r = api.register_tick(update,nullptr,&tick);
    if (r!=VISE_OK) (void)api.unsubscribe_event(subscription);
    return r;
}

VISE_PLUGIN_SHUTDOWN(const vise_host_api_v1*) {
    if (menuOpen) (void)api.emit_event("dmc:menu", "false");
    (void)api.unsubscribe_event(subscription);
    (void)api.unregister_tick(tick);
}
