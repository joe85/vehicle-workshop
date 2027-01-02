#include "menu_abi.hpp"
#include "garage.hpp"
#include <vise_game.hpp>
#include "pause.hpp"
#include "panel.hpp"
#include "rims.hpp"
#include "spawn.hpp"
#include "worker.hpp"
#include "vehicle_pool.hpp"

#include <windows.h>
#include "shortcut.hpp"
#include <algorithm>
#include <array>
#include <bit>
#include <format>
#include <memory>
#include <mutex>

extern "C" IMAGE_DOS_HEADER __ImageBase;

namespace {
using namespace workshop;
constexpr auto pageId = "vehicle_workshop";
constexpr size_t pageSize = 64;

fs::path modulePath() {
    std::wstring path(32768, L'\0');
    auto n = GetModuleFileNameW(reinterpret_cast<HMODULE>(&__ImageBase), path.data(), DWORD(path.size()));
    if (!n || n >= path.size()) return {};
    path.resize(n);
    return path;
}

struct Browser;
std::mutex gate;
Browser* active{};

// The trainer may queue a change for a script tick or invoke it on the UI thread.
// Check the session before dereferencing user, including during unload.
template<auto method, class... Args>
void dispatch(void* user, Args... args) noexcept {
    try {
        std::lock_guard lock(gate);
        if (active && active == user) (active->*method)(args...);
    } catch (...) {
        // Never propagate a C++ exception across a VISE callback.
    }
}

struct Browser {
    const vise_host_api_v1* host;
    vise_handle_t tick{}, hud{}, keyboard{};
    const PromptStyle prompts;
    Worker worker;
    Panel panel;
    Spawn spawn;
    Rims rims;
    bool viewingRims{};
    uint64_t soundDeadline{};
    SpawnShortcut shortcut;
    Garage garage;
    GarageInput input;
    bool padReported{}, audioReported{};
    vise_handle_t pauseRow{};
    uint64_t retryAt{};
    bool browsing{}, releasePhoto{}, sawPause{}, refreshRows{};
    std::string pending;
    bool pendingInside{}, exiting{};
    PauseResume resume;
    uint64_t cancelledUntil{};
    uint64_t openedAt{};
    Models models;
    size_t index{};
    std::string position;
    bool scanning = true, open = false, hidden = false, spawnInside = false;
    int hydraulics{};
    HMODULE module{};
    const Menu* menu{};
    GetState state{};
    Handle submenu{}, list{}, page{}, counter{}, gallery{}, refresh{}, feedback{}, inside{}, fitted{}, rim{}, hydraulicsRow{};
    std::string lastStatus;
    std::array<char, 32768> snapshot{};

    Browser(const vise_host_api_v1* api, Sources sources) : host(api), prompts(promptStyle(sources.runner)), worker(std::move(sources)) {
        worker.request({});
    }

    bool resident() const {
        return module && GetModuleHandleW(L"vise-menu.asi") == module;
    }

    bool canPreview() const { return vise_handle_valid(hud) && state; }

    enum class Page { Workshop, Other, Unknown };
    Page currentPage() {
        // The extension table only reports open/closed. The optional 0.9.1
        // export publishes the current page in a fixed JSON prefix. Fail closed
        // on any unknown schema, including a search or a different extension.
        if (!menu->is_menu_open()) return Page::Other;
        size_t length{};
        if (!state || state(snapshot.data(), snapshot.size(), &length) != VISE_OK
            || length >= snapshot.size()) return Page::Unknown;
        const std::string_view json(snapshot.data(), length);
        constexpr std::string_view prefix =
            R"({"ok":true,"menu_open":true,"search_active":false,"current_page":")";
        if (!json.starts_with(prefix)) return Page::Unknown;
        return json.substr(prefix.size()).starts_with(R"(ext_vehicle_workshop",)")
            ? Page::Workshop : Page::Other;
    }

    void detach() {
        if (submenu && resident()) menu->unregister_submenu(submenu);
        module = nullptr;
        menu = nullptr;
        state = nullptr;
        submenu = list = page = counter = gallery = refresh = 0;
        feedback = inside = fitted = rim = hydraulicsRow = 0;
        open = hidden = false;
        if (!scanning && !browsing) worker.cancel();
        panel.invalidate();
    }

    void updateSelection() {
        position = std::to_string(index + 1) + " / " + std::to_string(models.size());
        menu->set_info_text(counter, position.c_str());
        menu->set_label(list, models[index].c_str());
        const auto description = models[index] + "   |   Left / Right to browse. X or Select to "
            + (spawnInside ? "spawn inside." : "spawn ahead.");
        menu->set_description(list, description.c_str());
    }

    // The panel follows the row used last: the vehicles or the rims.
    std::string pictured() const {
        const auto id = viewingRims ? rims.picture() : std::string{};
        return id.empty() ? models[index] : "rim/" + id;
    }

    void updateRims() {
        if (!rim) return;
        menu->set_info_text(fitted, rims.status().c_str());
        menu->set_label(rim, rims.name(rims.index()).c_str());
        menu->set_int(rim, int32_t(rims.index() + 1));
    }

    void chooseRim(int32_t value) {
        if (!resident() || scanning || !rim) return;
        const auto count = int32_t(rims.count());
        if (value < 0 || value > count + 1) return;
        // The same extra stops as in the vehicle row, so Select can be told apart.
        if (value == int32_t(rims.index()) + 1) {
            if (currentPage() == Page::Workshop) rims.select();
            return;
        }
        rims.browse(size_t(value == 0 ? count : value == count + 1 ? 1 : value) - 1);
        viewingRims = true;
        updateRims();
        if (open) show(true);
    }

    void show(bool enable) {
        open = enable && canPreview() && !models.empty() && !scanning;
        panel.invalidate();
        if (!enable) viewingRims = false;
        if (open) worker.request(pictured());
        else if (!scanning) worker.cancel();
        if (gallery && canPreview()) menu->set_label(gallery, hidden ? "Open gallery" : "Close gallery");
    }

    void choose(int32_t value) {
        if (!resident() || scanning || models.empty()) return;
        const auto first = index / pageSize * pageSize;
        const int count = int(std::min(pageSize, models.size() - first));
        if (value < 0 || value > count + 1) return;
        // VISE Select re-emits the current integer. A choice row would advance
        // instead. Extra stops on both ends distinguish wrapping from Select.
        if (value == int(index - first) + 1) {
            if (currentPage() == Page::Workshop) requestSpawn(models[index], spawnInside);
            return;
        }
        if (value == 0 || value == count + 1) {
            value = value == 0 ? count : 1;
            menu->set_int(list, value);
        }
        const size_t next = first + size_t(value - 1);
        if (next == index) return;
        index = next;
        viewingRims = false;
        updateSelection();
        if (open) show(true);
    }

    void changePage(int32_t number) {
        if (!resident() || scanning || number < 1) return;
        const size_t next = size_t(number - 1) * pageSize;
        if (next >= models.size() || next / pageSize == index / pageSize) return;
        index = next;
        viewingRims = false;
        if (!rows()) detach();
        else if (open) show(true);
    }

    void setSpawnInside(int32_t value) {
        if (!resident() || scanning || models.empty()) return;
        spawnInside = value != 0;
        updateSelection();
    }

    void setHydraulics(int32_t value) {
        if (!resident() || scanning) return;
        const int next = std::clamp(int(value) - 1, 0, 1);
        if (next == hydraulics) return;
        hydraulics = next;
        if (menu->set_description)
            menu->set_description(hydraulicsRow,
                hydraulics == 0 ? "Hydraulics: Rotation" : "Hydraulics: Off");
        if (host->emit_event) {
            const std::string payload = hydraulics == 0
                ? R"({"mode":"rotation"})" : R"({"mode":"off"})";
            host->emit_event(host->ctx, vise::view("workshop:hydraulics:set_mode"),
                             vise::view(payload), 0u);
        }
    }

    void toggle() {
        if (!resident() || scanning) return;
        hidden = !hidden;
        show(!hidden);
    }

    void rescan() {
        if (!resident() || scanning || browsing) return;
        show(false);
        scanning = true;
        worker.request({});
        if (!rows()) detach();
    }

    bool rows() {
        for (auto* row : {&list, &page, &counter, &gallery, &refresh, &feedback, &inside, &fitted, &rim, &hydraulicsRow}) {
            if (*row) menu->unregister_item(*row);
            *row = 0;
        }
        if (scanning) return menu->register_info(pageId, "Scanning vehicles...", "", &counter) == VISE_OK;
        if (models.empty()) {
            if (menu->register_info(pageId, "No vehicles installed", "", &counter) != VISE_OK) return false;
        } else {
            const size_t first = index / pageSize * pageSize;
            const size_t count = std::min(pageSize, models.size() - first);
            if (menu->register_int(pageId, models[index].c_str(), "Left / Right to browse.",
                    int32_t(index - first + 1), 0, int32_t(count + 1), 1,
                    &dispatch<&Browser::choose, int32_t>, this, &list)
                    != VISE_OK) return false;
            if (models.size() > pageSize && menu->register_int(pageId, "Page", "Change vehicle page.",
                    int32_t(first / pageSize + 1), 1, int32_t((models.size() - 1) / pageSize + 1), 1,
                    &dispatch<&Browser::changePage, int32_t>, this, &page) != VISE_OK) return false;
            if (menu->register_info(pageId, "Position", "", &counter) != VISE_OK) return false;
            updateSelection();
            lastStatus = spawn.status();
            if (menu->register_info(pageId, "Spawn", lastStatus.empty() ? "X / Select" : lastStatus.c_str(),
                                    &feedback) != VISE_OK) return false;
            if (menu->register_toggle && menu->register_toggle(pageId, "Spawn inside",
                    "Enter the driver or pilot seat of the vehicle you spawn.", spawnInside,
                    &dispatch<&Browser::setSpawnInside, int32_t>, this, &inside) != VISE_OK) return false;
            if (!rims.empty()) {
                if (menu->register_info(pageId, "Rims", rims.status().c_str(), &fitted) != VISE_OK
                    || menu->register_int(pageId, rims.name(rims.index()).c_str(),
                        "Rims from Workshop's Wheels page. Left / Right to browse. Select to put them on the car you drive.",
                        int32_t(rims.index() + 1), 0, int32_t(rims.count() + 1), 1,
                        &dispatch<&Browser::chooseRim, int32_t>, this, &rim) != VISE_OK) return false;
            }
            if (menu->register_int(pageId, "Hydraulics",
                    "1 Rotation, 2 Off. Left / Right to change.",
                    hydraulics + 1, 1, 2, 1,
                    &dispatch<&Browser::setHydraulics, int32_t>, this, &hydraulicsRow) != VISE_OK) return false;
            if (canPreview()) {
                if (menu->register_action(pageId, hidden ? "Open gallery" : "Close gallery",
                        "Show or hide the preview until you leave Vehicle Workshop.",
                        &dispatch<&Browser::toggle>, this, &gallery) != VISE_OK) return false;
            } else if (menu->register_info(pageId, "Preview unavailable", "", &gallery) != VISE_OK) return false;
        }
        return menu->register_action(pageId, "Refresh vehicles", "Scan installed Workshop packages again.",
                                     &dispatch<&Browser::rescan>, this, &refresh) == VISE_OK;
    }

    void attach() {
        auto mod = GetModuleHandleW(L"vise-menu.asi");
        if (!mod) return;
        auto get = std::bit_cast<workshop::GetMenu>(GetProcAddress(mod, "vise_menu_get_ext_v1"));
        auto api = get ? get() : nullptr;
        if (!supported(api)) return;
        module = mod;
        menu = api;
        if (!menu->register_toggle) spawnInside = false;
        state = std::bit_cast<GetState>(GetProcAddress(mod, "vise_menu_dev_state"));
        if (menu->register_submenu(pageId, "Vehicle Workshop", "Browse installed vehicles and their previews.",
                                    &submenu) != VISE_OK || !rows()) detach();
    }

    // VISE dispatches pause commands through the UI router, independently of script ticks.
    static int32_t VISE_CALL selectPause(void* user, vise_handle_t entry) noexcept {
        try {
            std::lock_guard lock(gate);
            if (!active || active != user) return 0;
            auto& b = *active;
            if (b.browsing) return 1;
            if (vise::Host(b.host).set_pause_page_active(entry,true) != VISE_OK) return 0;
            b.browsing = true;
            b.openedAt = GetTickCount64();
            b.sawPause = false;
            b.input = {};
            b.exiting=false;
            b.padReported=false;
            if (b.open) b.show(false);
            b.pending.clear();
            b.resume={};
            b.cancelledUntil=0;
            if (!b.scanning) {
                b.worker.request({});
                b.scanning = true;
            }
            vise::Host(b.host).log(VISE_LOG_INFO,"[workshop-browser] Pause page opened");
            return 1;
        } catch (...) { return 0; }
    }

    static int32_t VISE_CALL pauseCommand(void* user, vise_handle_t, const vise_pause_command_v1*) noexcept {
        // The ABI distinguishes Accept only. Consume all routed events while our
        // page owns focus and read navigation once per HUD frame (including Back).
        std::lock_guard lock(gate);
        return active && active == user && active->browsing;
    }

    // A stock VISE host rejects KEY icons. Only upload pictures on hosts
    // advertising the paired-picture extension. VISE owns them for the session.
    uint64_t iconKey{};
    bool iconChecked{}, iconRetried{};
    uint64_t pauseIcon() {
        if (iconChecked) return iconKey;
        iconChecked=true;
        auto core=GetModuleHandleW(L"vise_core.dll");
        if (!core) return 0;
        using Supports=int(VISE_CALL*)();
        auto supports=std::bit_cast<Supports>(GetProcAddress(core,"vise_core_pause_picture_icons_v1"));
        if (!supports || !supports()) return 0;
        auto get=std::bit_cast<GetUI>(GetProcAddress(core,"vise_core_get_gameui_api"));
        vise_gameui_api_v1 ui{};
        if (!get || !get(&ui,sizeof(ui)) || ui.version!=VISE_GAMEUI_API_VERSION ||
            ui.size<offsetof(vise_gameui_api_v1,picture_rgba)+sizeof(ui.picture_rgba) ||
            !ui.picture_rgba) return 0;
        uint64_t normal{}, focused{};
        for (bool focus : {false,true}) {
            auto img=garageIcon(focus);
            auto code=ui.picture_rgba(ui.ctx,focus?"vw_garage_focused":"vw_garage",
                img.width,img.height,img.rgba.data(),img.rgba.size(),focus?&focused:&normal);
            if (code!=VISE_OK) {
                vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Pause icon unavailable");
                if (normal && ui.picture_release) ui.picture_release(ui.ctx,normal);
                iconChecked=code!=VISE_ERR_UNAVAILABLE;
                return 0;
            }
        }
        vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Uploaded both pause icons");
        return iconKey=normal;
    }

    void registerPause() {
        if (vise_handle_valid(pauseRow) || !vise_handle_valid(hud) || GetTickCount64()<retryAt) return;
        retryAt = GetTickCount64()+5000;
        vise::Host api(host);
        if (!api.has_pause_menu() || host->size < offsetof(vise_host_api_v1,return_to_pause_entry)
                +sizeof(host->return_to_pause_entry) || !host->set_pause_page_active
                || !host->return_to_pause_entry || !host->unregister_pause_entry) return;
        vise_pause_entry_desc_v1 desc{};
        desc.size=sizeof(desc);
        // VISE 0.9.10 VISE_PAUSE_ENTRY_FLAG_TOP_LEVEL. Our pinned 0.9.1 SDK
        // predates the flag and places zero-flag entries directly on Pause.
        desc.flags=1u;
        desc.label=view("Vehicle Workshop");
        desc.user=this;
        desc.on_select=&selectPause;
        desc.on_command=&pauseCommand;
        vise_handle_t row{};
        desc.icon_key=pauseIcon();
        if (!iconChecked && !iconRetried) {
            // Allow one retry while the game UI initializes, then use stock.
            iconRetried=true;
            retryAt=GetTickCount64()+500;
            return;
        }
        if (desc.icon_key) desc.icon_kind=VISE_PAUSE_ICON_KEY;
        auto result=api.register_pause_entry(&desc,&row);
        if (desc.icon_key && (result==VISE_ERR_NOT_SUPPORTED || result==VISE_ERR_INVALID_ARG)) {
            desc.icon_key=0;
            desc.icon_kind=VISE_PAUSE_ICON_DEFAULT;
            result=api.register_pause_entry(&desc,&row);
        }
        if (result==VISE_ERR_INVALID_ARG) {
            desc.flags=0;
            result=api.register_pause_entry(&desc,&row);
        }
        if (result==VISE_OK && vise_handle_valid(row)) {
            pauseRow=row;
            api.log(VISE_LOG_INFO,"[workshop-browser] Vehicle Workshop pause row registered");
        }
    }

    void closePause(bool back) {
        vise::Host api(host);
        if (!back || api.return_to_pause_entry(pauseRow)!=VISE_OK)
            api.set_pause_page_active(pauseRow,false);
        browsing=false;
        input.releaseController();
        releasePhoto=true;
        api.log(VISE_LOG_INFO,"[workshop-browser] Pause page closed");
    }

    void finishExit() {
        closePause(true);
        if (!pending.empty()) resume.begin(GetTickCount64());
    }

    void expirePending(uint64_t now) {
        if (pending.empty() || !resume.expired(now)) return;
        vise::Host(host).log(VISE_LOG_WARN,"[workshop-browser] Cancelled pending spawn "+pending);
        pending.clear();
        resume={};
        cancelledUntil=now+3000;
    }

    void serviceResume(uint64_t now) {
        expirePending(now);
        if (pending.empty() || !resume.shouldClose(now)) return;
        auto core=GetModuleHandleW(L"vise_core.dll");
        auto get=core ? std::bit_cast<GetUI>(GetProcAddress(core,"vise_core_get_gameui_api")) : nullptr;
        const auto result=resumeGame(get);
        if (result==VISE_ERR_NOT_SUPPORTED || result==VISE_ERR_INTERNAL) resume.manual=true;
        vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Pause close for "+pending+
            " attempt="+std::to_string(resume.attempts)+" status="+std::to_string(result));
    }

    void poll(double seconds) {
        vehicle_pool::report(host);
        if (submenu && !resident()) detach();
        registerPause();
        expirePending(GetTickCount64());
        if (browsing || !pending.empty()) {
            vise::game::NativeInvoker game(host);
            vise::NativeCall call;
            if (game.ready() && game.call_raw(vise::natives::MISC::_GET_PAUSE_STATE_FLAGS,call)
                    && call.ctx.return_count) {
                const bool paused = game.read_return<uint32_t>(call)!=0;
                if (paused) sawPause=true;
                if (!paused && (sawPause || GetTickCount64()-openedAt>500)) {
                    if (browsing) {
                        closePause(false);
                        if (!pending.empty()) resume.begin(GetTickCount64());
                    }
                    // The previous spawn may still be finishing its effect.
                    // Never close a new pause menu while waiting for that slot.
                    if (!pending.empty()) resume.resumed=true;
                    if (!pending.empty() && requestSpawn(pending,pendingInside,garage.spawnEffect())) {
                        pending.clear();
                        resume={};
                        vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Resumed, requesting vehicle");
                    }
                }
            }
        }
        const bool submitted = spawn.submitted();
        spawn.tick(host, seconds);
        const auto sound=spawn.takeSound();
        const auto now=GetTickCount64();
        if (sound) soundDeadline=now+1000;
        // Keep tracking through the tail even if the vehicle has driven away.
        if (now<soundDeadline || worker.effectPlaying()) {
            vise::game::NativeInvoker game(host);
            using namespace vise::natives;
            const auto pos=game.call<vise::Vec3>(CAMERA::GET_FINAL_RENDERED_CAM_COORD);
            const auto rot=game.call<vise::Vec3>(CAMERA::GET_FINAL_RENDERED_CAM_ROT,2);
            worker.listen({pos,rot},sound);
            if (sound) {
                const auto& p=sound->origin;
                vise::Host(host).log(VISE_LOG_INFO,std::format(
                    "[workshop-browser] {} sound at {:.1f},{:.1f},{:.1f}, camera {:.1f},{:.1f},{:.1f}",
                    sound->effect==SpawnEffect::Lightning ? "Lightning" : "Transporter",
                    p.x,p.y,p.z,pos.x,pos.y,pos.z));
            }
            if (soundDeadline && worker.effectPlaying()) {
                soundDeadline=0;
                vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Started positional audio for "+spawn.modelId());
            }
        }
        if (!submitted && spawn.submitted()) garage.accepted(spawn.modelId());
        if (lastStatus != spawn.status()) {
            lastStatus = spawn.status();
            if (!lastStatus.empty()) vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] "+lastStatus);
            if (feedback) menu->set_info_text(feedback, lastStatus.empty() ? "X / Select" : lastStatus.c_str());
        }
        if (rims.tick(host, seconds)) {
            updateRims();
            if (open && viewingRims) show(true);
        }
        if (auto worn = rims.takeSave()) worker.save(std::move(*worn));
        loadVehicles();
        if (refreshRows && !browsing) {
            refreshRows=false;
            if (submenu && !rows()) detach();
        }
        if (!submenu) attach();
    }

    bool requestSpawn(const std::string& id, bool insideCar, SpawnEffect effect=SpawnEffect::Instant) {
        return spawn.request(id, insideCar, effect, garage.livery(id));
    }

    // During a native pause the game can suspend all script ticks. The HUD
    // can still collect the worker's result. Leave trainer changes to poll().
    void loadVehicles() {
        if (scanning) {
            if (auto result = worker.takeCatalog()) {
                auto selected = models.empty() ? std::string{} : models[index];
                models.clear();
                for (const auto& car : result->cars) models.push_back(car.id);
                rims.load(std::move(result->rims));
                garage.load(std::move(*result));
                const auto match = std::find(models.begin(), models.end(), selected);
                index = match == models.end() ? 0 : size_t(match - models.begin());
                scanning = false;
                refreshRows=true;
            }
        }
    }

    void key(uint32_t vk, int32_t down, uint32_t modifiers) {
        if (down && !(modifiers & (VISE_KEY_MOD_REPEAT | VISE_KEY_MOD_CTRL | VISE_KEY_MOD_ALT))
                && browsing) input.press(vk);
    }

    bool drawGarage(const Draw& d) {
        if (releasePhoto) {
            garage.release(d,worker);
            releasePhoto=false;
        }
        if (!browsing) return false;
        loadVehicles();
        panel.release(d);
        auto cmd=garage.action(input.poll());
        if (!audioReported && worker.audioStatus()!=Worker::AudioStatus::Idle) {
            audioReported=true;
            if (worker.audioStatus()==Worker::AudioStatus::Playing)
                vise::Host(host).log(VISE_LOG_INFO,"[workshop-browser] Playing installed pause menu effects");
            else vise::Host(host).log(VISE_LOG_WARN,"[workshop-browser] Pause bank or audio device unavailable");
        }
        if (!padReported && (input.controller.sdl || input.controller.xinput || input.controller.hid)) {
            padReported=true;
            vise::Host(host).log(VISE_LOG_INFO,input.controller.hid ?
                "[workshop-browser] PlayStation controller connected via HID" :
                input.controller.sony ?
                "[workshop-browser] PlayStation controller connected via SDL3" :
                input.controller.sdl ? "[workshop-browser] SDL3 controller connected" :
                "[workshop-browser] XInput controller connected");
        }
        if (!Panel::supported(d) || !d.draw_line) {
            closePause(true);
            return true;
        }
        if (exiting) {
            if (input.exitReady(GetTickCount64())) {
                finishExit();
                return true;
            }
        } else if (cmd==Command::Close) {
            if (garage.soundEnabled()) worker.play(Cue::Back);
            exiting=true;
        } else if (!scanning) {
            if (cmd==Command::Spawn) {
                if (auto car=garage.selection()) {
                    if (garage.soundEnabled()) worker.play(Cue::Accept);
                    pending=car->id;
                    pendingInside=spawnInside;
                    exiting=true;
                }
            } else if (cmd==Command::Inside) {
                if (garage.soundEnabled()) worker.play(Cue::Accept);
                spawnInside=!spawnInside;
                if (inside && menu->set_toggle_state) menu->set_toggle_state(inside,spawnInside);
                if (list) updateSelection();
            } else if (cmd!=Command::None) worker.play(garage.navigate(cmd,worker));
        }
        const auto style=input.prompts(prompts);
        garage.paint(d,worker,scanning,style!=PromptStyle::Keys,spawnInside,spawn.status(),style==PromptStyle::PlayStation);
        return true;
    }

    void render(const Draw* d) {
        if (!d) return;
        if (submenu && !resident()) detach();
        if (drawGarage(*d)) {
            shortcut.sample(false,false);
            return;
        }
        const auto now=GetTickCount64();
        serviceResume(now);
        spawn.draw(*d);
        if ((!pending.empty() || spawn.notice() || now<cancelledUntil) && d->draw_rect && d->draw_text_px) {
            const auto h=d->viewport_height, w=d->viewport_width;
            d->draw_rect(d->ctx,w-.54f*h,.05f*h,.51f*h,.06f*h,.12f,.12f,.17f,1,0);
            const char* message=now<cancelledUntil ? "Spawn cancelled. Please try again." :
                pending.empty() ? spawn.status().c_str() :
                resume.resumed ? "Finishing previous spawn..." :
                resume.manual ? "Resume to spawn your vehicle" : "Resuming game...";
            d->draw_text_px(d->ctx,w-.285f*h,.065f*h,view(message),.023f*h,
                            VISE_TEXT_WEIGHT_SEMIBOLD,1,1,1,1,VISE_TEXT_ALIGN_CENTER);
        }
        const auto current = submenu && !scanning && !models.empty() ? currentPage() : Page::Other;
        if (shortcut.poll(current == Page::Workshop)) requestSpawn(models[index], spawnInside);
        if (current == Page::Other) hidden = false;
        if (current != Page::Workshop || !Panel::supported(*d)) {
            panel.release(*d);
            if (open) show(false);
            if (current != Page::Other && gallery && canPreview()) menu->set_label(gallery, "Preview unavailable");
            return;
        }
        if (hidden) {
            panel.release(*d);
            return;
        }
        if (!open) show(true);
        if (auto image = worker.takeImage()) panel.upload(*d, *image);
        if (viewingRims) panel.paint(*d, rims.name(rims.index()), "Rims");
        else panel.paint(*d, models[index], position);
    }

    void unregister() {
        if (vise_handle_valid(pauseRow)) vise::Host(host).unregister_pause_entry(pauseRow);
        if (vise_handle_valid(keyboard)) host->unregister_key(host->ctx,keyboard);
        if (vise_handle_valid(hud)) host->unregister_hud(host->ctx, hud);
        if (vise_handle_valid(tick)) host->unregister_tick(host->ctx, tick);
        detach();
    }
};
}

VISE_PLUGIN_ENTRY(const vise_host_api_v1* host, vise_plugin_info_v1* info) {
    if (!vise_host_compatible(host)) return VISE_ERR_ABI_MISMATCH;
    if (!info || !host->register_tick || !host->unregister_tick) return VISE_ERR_INVALID_ARG;
    try {
        std::lock_guard lock(gate);
        if (active) return VISE_ERR_ALREADY_REGISTERED;
        const auto path = modulePath();
        if (path.empty()) return VISE_ERR_UNAVAILABLE;
        auto session = std::make_unique<Browser>(host, locate(path));
        *info = {sizeof(*info), VISE_ABI_MAJOR, VISE_ABI_MINOR, view("workshop-browser"),
                 view("1.2.0"), view("Vehicle Workshop")};
        const auto status = host->register_tick(host->ctx, &dispatch<&Browser::poll, double>,
                                                session.get(), &session->tick);
        if (status != VISE_OK) return status;
        if (host->register_hud && host->unregister_hud &&
            host->register_hud(host->ctx, &dispatch<&Browser::render, const Draw*>,
                               session.get(), &session->hud) != VISE_OK) session->hud = {};
        if (vise_handle_valid(session->hud)
                && host->size >= offsetof(vise_host_api_v1,unregister_key)+sizeof(host->unregister_key)
                && host->register_key && host->unregister_key
                && host->register_key(host->ctx, &dispatch<&Browser::key,uint32_t,int32_t,uint32_t>,
                                      session.get(), &session->keyboard) != VISE_OK) session->keyboard = {};
        // Startup configuration is consumed before the first script tick.
        vehicle_pool::start(host);
        active = session.release();
#ifdef WORKSHOP_RESPAWN_TRACE
        vise::Host(host).log(VISE_LOG_INFO, "[workshop-browser] [spawn-trace] Repeat spawn diagnostic enabled, wait=10s");
#endif
        // Resolve the menu on the first tick, after plugin initialization order settles.
        return VISE_OK;
    } catch (...) {
        return VISE_ERR_INTERNAL;
    }
}

VISE_PLUGIN_SHUTDOWN(const vise_host_api_v1* host) {
    std::unique_ptr<Browser> session;
    {
        std::lock_guard lock(gate);
        if (!active || (host && active->host != host)) return;
        session.reset(active);
        active = nullptr;
    }
    // No borrowed draw table is valid here. Normal closes release in render().
    // If the host has stopped frames mid-gallery, the overlay owns final teardown.
    session->unregister();
}
