#include "menu_abi.hpp"
#include "panel.hpp"
#include "spawn.hpp"
#include "worker.hpp"

#include <windows.h>
#include "shortcut.hpp"
#include <algorithm>
#include <array>
#include <bit>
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
    vise_handle_t tick{}, hud{};
    Worker worker;
    Panel panel;
    Spawn spawn;
    SpawnShortcut shortcut;
    Models models;
    size_t index{};
    std::string position;
    bool scanning = true, open = false, hidden = false, spawnInside = false;
    HMODULE module{};
    const Menu* menu{};
    GetState state{};
    Handle submenu{}, list{}, page{}, counter{}, gallery{}, refresh{}, feedback{}, inside{};
    std::string lastStatus;
    std::array<char, 32768> snapshot{};

    Browser(const vise_host_api_v1* api, Sources sources) : host(api), worker(std::move(sources)) {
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
        feedback = inside = 0;
        open = hidden = false;
        if (!scanning) worker.cancel();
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

    void show(bool enable) {
        open = enable && canPreview() && !models.empty() && !scanning;
        panel.invalidate();
        if (open) worker.request(models[index]);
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
            if (currentPage() == Page::Workshop) spawn.request(models[index], spawnInside);
            return;
        }
        if (value == 0 || value == count + 1) {
            value = value == 0 ? count : 1;
            menu->set_int(list, value);
        }
        const size_t next = first + size_t(value - 1);
        if (next == index) return;
        index = next;
        updateSelection();
        if (open) show(true);
    }

    void changePage(int32_t number) {
        if (!resident() || scanning || number < 1) return;
        const size_t next = size_t(number - 1) * pageSize;
        if (next >= models.size() || next / pageSize == index / pageSize) return;
        index = next;
        if (!rows()) detach();
        else if (open) show(true);
    }

    void setSpawnInside(int32_t value) {
        if (!resident() || scanning || models.empty()) return;
        spawnInside = value != 0;
        updateSelection();
    }

    void toggle() {
        if (!resident() || scanning) return;
        hidden = !hidden;
        show(!hidden);
    }

    void rescan() {
        if (!resident() || scanning) return;
        show(false);
        scanning = true;
        worker.request({});
        if (!rows()) detach();
    }

    bool rows() {
        for (auto* row : {&list, &page, &counter, &gallery, &refresh, &feedback, &inside}) {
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

    void poll(double seconds) {
        if (submenu && !resident()) detach();
        spawn.tick(host, seconds);
        if (feedback && lastStatus != spawn.status()) {
            lastStatus = spawn.status();
            menu->set_info_text(feedback, lastStatus.empty() ? "X / Select" : lastStatus.c_str());
        }
        if (scanning) {
            if (auto result = worker.takeModels()) {
                auto selected = models.empty() ? std::string{} : models[index];
                models = std::move(*result);
                const auto match = std::find(models.begin(), models.end(), selected);
                index = match == models.end() ? 0 : size_t(match - models.begin());
                scanning = false;
                if (submenu && !rows()) detach();
            }
        }
        if (!submenu) attach();
    }

    void render(const Draw* d) {
        if (!d) return;
        if (submenu && !resident()) detach();
        const auto current = submenu && !scanning && !models.empty() ? currentPage() : Page::Other;
        if (shortcut.poll(current == Page::Workshop)) spawn.request(models[index], spawnInside);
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
        panel.paint(*d, models[index], position);
    }

    void unregister() {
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
                 view("1.1.0"), view("Vehicle Workshop")};
        const auto status = host->register_tick(host->ctx, &dispatch<&Browser::poll, double>,
                                                session.get(), &session->tick);
        if (status != VISE_OK) return status;
        if (host->register_hud && host->unregister_hud &&
            host->register_hud(host->ctx, &dispatch<&Browser::render, const Draw*>,
                               session.get(), &session->hud) != VISE_OK) session->hud = {};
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
