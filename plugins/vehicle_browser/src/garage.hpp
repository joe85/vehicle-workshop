#pragma once
#include "controller.hpp"
#include "panel.hpp"
#include "spawn_effect.hpp"
#include "worker.hpp"
#include <array>

namespace workshop {
Image garageIcon(bool focused);
enum class Section { Vehicles, Options, Help };
enum class Command {
    None, Close, Up, Down, Previous, Next,
    Favorite, View, Inside, Spawn, PrevSection, NextSection, EnterGrid, LeaveGrid, LeavePhoto, ToggleSound, NextEffect, PreviousEffect
};

class GarageInput {
    unsigned previous_{};
    uint64_t repeatAt_{};
    bool armed_{}, deviceKnown_{}, keyboardReady_{true};
    uint64_t releasedAt_{};
    unsigned taps_{};
    HidReader hid_;
public:
    void press(uint32_t key);
    void releaseController() { hid_.reset(); }
    static unsigned commandsForPad(uint16_t buttons);
    bool pad{};
    PadState controller{};
    PromptStyle prompts(PromptStyle configured) const {
        if (configured!=PromptStyle::Auto) return configured;
        if (!pad) return PromptStyle::Keys;
        return controller.sony ? PromptStyle::PlayStation : PromptStyle::Xbox;
    }
    Command sample(unsigned keys, unsigned buttons, uint64_t now, bool keyboardEnabled=true);
    bool exitReady(uint64_t now);
    Command poll();
};

class Garage {
    static constexpr size_t columns=3, pageSize=columns*3;
    struct Category { std::string name; size_t count; };
    std::vector<Category> categories_;
    void categories();
    Catalog catalog_;
    Models recent_;
    std::vector<size_t> visible_;
    size_t index_{};
    size_t tab_{};
    int option_{}, topic_{};
    int hydraulics_{};
    bool hydraulicsOpen_{}, hydraulicsChanged_{};
    Section section_{};
    SpawnEffect effect_=SpawnEffect::Transporter;
    bool sound_{true}, showMake_{true}, grid_{}, detail_{};
    Angle angle_{};
    void filter(std::string_view keep = {});
    bool favorite(const Car& car) const;
    struct Tile {
        std::string id;
        Angle angle{};
        uint32_t canvas{};
        float aspect{};
        bool loaded{};
        void release(const Draw& d);
        void upload(const Draw& d, const Image& image);
    };
    Tile photo_, heading_, hints_;
    std::array<Tile,pageSize> tiles_;
    size_t pendingTile_=pageSize;
    void releaseGrid(const Draw& d, Worker& worker);
    void paintGrid(const Draw& d, Worker& worker);
    int hintState_ = -1, headerState_ = -1;
    void releasePhoto(const Draw& d, Worker& worker);
public:
    Section section() const { return section_; }
    bool showMake() const { return showMake_; }
    SpawnEffect spawnEffect() const { return effect_; }
    bool soundEnabled() const { return sound_; }
    int hydraulics() const { return hydraulics_; }
    bool hydraulicsOpen() const { return hydraulicsOpen_; }
    bool takeHydraulicsChange() { return std::exchange(hydraulicsChanged_, false); }
    bool inGrid() const { return grid_; }
    bool inDetail() const { return detail_; }
    size_t count() const { return visible_.size(); }
    Command action(Command cmd) const;
    const Car* selection() const;
    void load(Catalog catalog);
    void accepted(const std::string& id);
    Cue navigate(Command cmd, Worker& worker);
    void release(const Draw& d, Worker& worker);
    void paint(const Draw& d, Worker& worker, bool scanning, bool pad, bool inside, std::string_view status, bool sony=false);
};

}
