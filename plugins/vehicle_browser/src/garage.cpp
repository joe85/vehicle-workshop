#include "garage.hpp"
#include <windows.h>
#include <Xinput.h>
#include <algorithm>
#include <bit>
#include <utility>

namespace workshop {
namespace {
constexpr unsigned bit(Command cmd) { return 1u << unsigned(cmd); }
constexpr auto arrows = bit(Command::Up) | bit(Command::Down);
struct Binding { Command cmd; int key; WORD button; };
constexpr Binding bindings[] = {
    {Command::Close, VK_ESCAPE, XINPUT_GAMEPAD_B},
    {Command::Close, VK_BACK, 0},
    {Command::Close, VK_RBUTTON, 0},
    {Command::Up, VK_UP, XINPUT_GAMEPAD_DPAD_UP},
    {Command::Down, VK_DOWN, XINPUT_GAMEPAD_DPAD_DOWN},
    {Command::Previous, VK_LEFT, XINPUT_GAMEPAD_DPAD_LEFT},
    {Command::Next, VK_RIGHT, XINPUT_GAMEPAD_DPAD_RIGHT},
    {Command::PrevSection, 'Q', XINPUT_GAMEPAD_LEFT_SHOULDER},
    {Command::NextSection, 'E', XINPUT_GAMEPAD_RIGHT_SHOULDER},
    {Command::Favorite, 'F', XINPUT_GAMEPAD_Y},
    {Command::View, 'V', XINPUT_GAMEPAD_X},
    {Command::Inside, 'I', XINPUT_GAMEPAD_BACK},
    {Command::Spawn, VK_RETURN, XINPUT_GAMEPAD_A},
};
}

void GarageInput::press(uint32_t key) {
    for (auto b : bindings) if (uint32_t(b.key)==key) taps_ |= bit(b.cmd);
}

Command GarageInput::sample(unsigned keys, unsigned buttons, uint64_t now, bool keyboardEnabled) {
    // Ignore keys held across Alt+Tab without interrupting the controller.
    if (!keyboardEnabled) keyboardReady_=false;
    else if (!keys) keyboardReady_=true;
    if (!keyboardReady_) keys=0;
    // The pause router may already have released Accept. Prefer a connected
    // controller until we see a specific input, including a held entry button.
    if (buttons || keys) {
        pad=buttons!=0;
        deviceKnown_=true;
    } else if (!deviceKnown_) pad=controller.hid || controller.sdl || controller.xinput;
    const auto down = keys | buttons;
    auto edge = down & ~previous_;
    previous_ = down;
    // Require release on page entry. Never repeat a spawn.
    if (!armed_) {
        armed_ = !down;
        return Command::None;
    }
    if (edge & arrows) repeatAt_ = now + 350;
    else if (!edge && (down & arrows) && now >= repeatAt_) {
        edge = down & arrows;
        repeatAt_ = now + 125;
    }
    if (!edge) return Command::None;
    return Command(std::countr_zero(edge));
}

unsigned GarageInput::commandsForPad(uint16_t buttons) {
    unsigned mask{};
    for (auto b : bindings) if (buttons & b.button) mask |= bit(b.cmd);
    return mask;
}

Command GarageInput::poll() {
    unsigned keys = std::exchange(taps_, 0u);
    DWORD process{};
    GetWindowThreadProcessId(GetForegroundWindow(), &process);
    const bool keyboardEnabled=process==GetCurrentProcessId() &&
        !(GetAsyncKeyState(VK_CONTROL) & 0x8000) && !(GetAsyncKeyState(VK_MENU) & 0x8000);
    if (!hid_) hid_=openHid();
    controller=readControllers(hid_.get());
    if (keyboardEnabled)
        for (auto b : bindings) if (GetAsyncKeyState(b.key) & 0x8000) keys |= bit(b.cmd);
    return sample(keys, commandsForPad(controller.buttons), GetTickCount64(), keyboardEnabled);
}

bool GarageInput::exitReady(uint64_t now) {
    // Keep consuming routed input until the title has processed release.
    if (previous_ & (bit(Command::Close) | bit(Command::Spawn))) releasedAt_=0;
    else if (!releasedAt_) releasedAt_=now;
    return releasedAt_ && now-releasedAt_>=120;
}

const Car* Garage::selection() const {
    return visible_.empty() ? nullptr : &catalog_.cars[visible_[index_]];
}

bool Garage::favorite(const Car& car) const {
    return std::ranges::find(catalog_.favorites, car.id) != catalog_.favorites.end();
}

void Garage::categories() {
    categories_={{"All Vehicles",catalog_.cars.size()},{"Favorites",0},{"Recent",0}};
    for (const auto& car : catalog_.cars) {
        categories_[1].count+=favorite(car);
        categories_[2].count+=std::ranges::find(recent_,car.id)!=recent_.end();
    }
    for (const char* name : {"Cars","Motorcycles","Trucks","Aircraft","Boats","Military","Bicycles","Other"}) {
        auto count=std::ranges::count(catalog_.cars,name,&Car::category);
        if (count) categories_.push_back({name,size_t(count)});
    }
}

void Garage::filter(std::string_view keep) {
    visible_.clear();
    const auto& cars = catalog_.cars;
    for (size_t i = 0; i < cars.size(); ++i) {
        const auto& c = cars[i];
        if (tab_ == 1 && !favorite(c)) continue;
        if (tab_ == 2 && std::ranges::find(recent_, c.id) == recent_.end()) continue;
        if (tab_>=3 && c.category!=categories_[tab_].name) continue;
        visible_.push_back(i);
    }
    if (tab_ == 2) {
        std::ranges::sort(visible_, {}, [&](size_t i){ return std::ranges::find(recent_, cars[i].id); });
    }
    if (visible_.empty()) grid_=detail_=false;
    index_ = 0;
    for (size_t j = 0; j < visible_.size(); ++j)
        if (cars[visible_[j]].id == keep) index_ = j;
}

void Garage::load(Catalog catalog) {
    const auto keep = selection() ? selection()->id : std::string{};
    catalog_ = std::move(catalog);
    section_ = Section::Vehicles;
    option_ = topic_ = 0;
    tab_ = 0;
    angle_ = Angle::Quarter;
    grid_=detail_=false;
    categories();
    filter(keep);
}

void Garage::accepted(const std::string& id) {
    std::erase(recent_, id);
    recent_.insert(recent_.begin(), id);
    if (recent_.size() > 20) recent_.pop_back();
    categories();
    if (tab_ == 2) filter(id);
}

Command Garage::action(Command cmd) const {
    if (hydraulicsOpen_) {
        if (cmd==Command::Close || cmd==Command::Up || cmd==Command::Down || cmd==Command::Spawn)
            return cmd;
        return Command::None;
    }
    if (section_==Section::Vehicles) {
        if (cmd==Command::Close && detail_) return Command::LeavePhoto;
        if (cmd==Command::Close && grid_) return Command::LeaveGrid;
        if (!grid_) {
            if (cmd==Command::Next || cmd==Command::Spawn)
                return selection()?Command::EnterGrid:Command::None;
            if (cmd==Command::Favorite || cmd==Command::View) return Command::None;
        }
        return cmd;
    }
    if (cmd==Command::PrevSection ||
        cmd==Command::NextSection || cmd==Command::Close ||
        cmd==Command::Up || cmd==Command::Down) return cmd;
    if (section_==Section::Options && option_==3 && cmd==Command::View) return cmd;
    if (section_==Section::Options && (cmd==Command::Previous ||
        cmd==Command::Next || cmd==Command::Spawn))
        return option_==0 ? Command::Inside : option_==1 ? Command::View :
               option_==2 ? Command::ToggleSound :
               cmd==Command::Previous ? Command::PreviousEffect : Command::NextEffect;
    return Command::None;
}

Cue Garage::navigate(Command cmd, Worker& worker) {
    const auto motion=cmd==Command::Up ? Cue::Up : cmd==Command::Down ? Cue::Down :
        (cmd==Command::Previous || cmd==Command::PrevSection) ? Cue::Left : Cue::Right;
    const auto cue=[this](Cue c){ return sound_ ? c : Cue::Silent; };
    if (cmd==Command::NextSection || cmd==Command::PrevSection) {
        section_ = Section((int(section_)+(cmd==Command::NextSection ? 1 : 2))%3);
        return cue(motion);
    }
    if (hydraulicsOpen_) {
        if (cmd==Command::Up || cmd==Command::Down) {
            hydraulics_=(hydraulics_+(cmd==Command::Down ? 1 : 2))%3;
            return cue(motion);
        }
        if (cmd==Command::Spawn) {
            hydraulicsOpen_=false;
            hydraulicsChanged_=true;
            return cue(Cue::Accept);
        }
        if (cmd==Command::Close) {
            hydraulicsOpen_=false;
            return cue(Cue::Back);
        }
        return Cue::Silent;
    }
    if (section_==Section::Options) {
        if (cmd==Command::Up || cmd==Command::Down) {
            option_=(option_+(cmd==Command::Down ? 1 : 3))%4;
            return cue(motion);
        }
        if (cmd==Command::View) {
            if (option_==3) hydraulicsOpen_=true;
            else showMake_=!showMake_;
        }
        else if (cmd==Command::NextEffect || cmd==Command::PreviousEffect)
            effect_=SpawnEffect((int(effect_)+(cmd==Command::NextEffect ? 1 : 2))%3);
        else if (cmd==Command::ToggleSound) sound_=!sound_;
        else return Cue::Silent;
        return cue(Cue::Accept);
    }
    if (section_==Section::Help) {
        if (cmd!=Command::Up && cmd!=Command::Down) return Cue::Silent;
        topic_=(topic_+(cmd==Command::Down ? 1 : 3))%4;
        return cue(motion);
    }
    if (cmd==Command::EnterGrid && selection()) { grid_=true; return cue(Cue::Select); }
    if (cmd==Command::LeavePhoto) { detail_=false; return cue(Cue::Back); }
    if (cmd==Command::LeaveGrid) { grid_=detail_=false; return cue(Cue::Back); }
    if (!grid_) {
        if ((cmd==Command::Up || cmd==Command::Down) && !categories_.empty()) {
            tab_=(tab_+(cmd==Command::Down?1:categories_.size()-1))%categories_.size();
            filter();
            return cue(motion);
        }
        return Cue::Silent;
    }
    if (const auto* car=selection()) {
        const size_t n=visible_.size(), before=index_;
        switch (cmd) {
        case Command::Up:
            if (index_>=columns) index_-=columns;
            else index_=std::min(n-1,(n-1)/columns*columns+index_);
            break;
        case Command::Down:
            index_=index_/columns==(n-1)/columns ? index_%columns : std::min(index_+columns,n-1);
            break;
        case Command::Previous:
            if (detail_) index_=(index_+n-1)%n;
            else if (index_%columns==0) { grid_=false; return cue(Cue::Back); }
            else --index_;
            break;
        case Command::Next: index_=(index_+1)%n; break;
        case Command::Favorite:
            if (favorite(*car)) std::erase(catalog_.favorites, car->id);
            else catalog_.favorites.push_back(car->id);
            worker.save(catalog_.favorites);
            categories();
            if (tab_ == 1) filter();
            return cue(Cue::Accept);
        case Command::View:
            angle_ = detail_ ? Angle((int(angle_) + 1) % 4) : Angle::Quarter;
            detail_=true;
            return cue(Cue::Select);
        default: break;
        }
        if (before!=index_) return cue(motion);
    }
    return Cue::Silent;
}
}
