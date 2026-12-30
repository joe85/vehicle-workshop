#pragma once
#include "collection.hpp"
#include <vise_game.hpp>
#include <optional>
#include <unordered_map>
#include <utility>

namespace workshop {
// Puts the rims from Workshop's Wheels page on the car the player drives.
// The menu only browses and queues a choice. All game calls run from tick().
class Rims {
    struct Part { uint32_t item{}, slot{}; };
    struct Check {
        vise::NativeHandle car;
        std::string model, name, rim;
        std::vector<Part> parts;
        double at{};
        bool retried{}, quiet{};
    };
    RimList list_;
    std::unordered_map<uint64_t, std::string> models_;
    vise::NativeHandle car_{}, seen_{};
    std::string model_, status_;
    size_t index_{};
    std::optional<size_t> pending_;
    std::optional<Check> check_;
    std::optional<RimChoices> save_;
    double clock_{}, next_{};

    size_t worn(const std::string& model) const;
    std::vector<Part> parts(size_t choice) const;
    void enter(const vise::game::NativeInvoker& game, vise::NativeHandle car);
    void apply(const vise::game::NativeInvoker& game, size_t choice, bool quiet);
    void verify(const vise::game::NativeInvoker& game);
public:
    void load(RimList list);
    bool empty() const { return list_.rims.empty(); }
    // The first choice is always the rims the car came with.
    size_t count() const { return list_.rims.size() + 1; }
    size_t index() const { return index_; }
    const std::string& name(size_t choice) const;
    // The library picture to show, or empty for the car's own rims.
    std::string picture() const { return index_ ? list_.rims[index_ - 1].id : std::string{}; }
    void browse(size_t choice) { if (choice < count()) index_ = choice; }
    void select() { pending_ = index_; }
    const std::string& status() const { return status_; }
    // Returns whether the status or the highlighted rim changed.
    bool tick(const vise_host_api_v1* host, double seconds);
    std::optional<RimChoices> takeSave() { return std::exchange(save_, {}); }
};
}
