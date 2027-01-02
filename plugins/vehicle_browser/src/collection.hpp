#pragma once
#include <cstdint>
#include <filesystem>
#include <map>
#include <string>
#include <vector>

namespace workshop {
namespace fs = std::filesystem;
using Models = std::vector<std::string>;
struct Car {
    std::string id, make, name;
    std::string category{"Other"};
    std::uint64_t installedAt{};
};
// A rim from Workshop's Wheels page: its name, its part in the game and its id in the library.
struct Rim { std::string name, part, id; };
// The rim that each car wears, by its part. Cars on their own rims are not listed.
using RimChoices = std::map<std::string, std::string>;
struct RimList {
    std::vector<Rim> rims;
    // The cars that can wear them, each with its own front and optional rear rim.
    std::map<std::string, Models> cars;
    RimChoices worn;
};
struct Catalog {
    std::vector<Car> cars;
    Models favorites;
    RimList rims;
    std::map<std::string, uint32_t> liveries;
};
enum class PromptStyle { Auto, Keys, Xbox, PlayStation };
PromptStyle promptStyle(const fs::path& runner);
enum class Angle { Quarter, Front, Side, Rear };
struct Image {
    uint32_t width{}, height{};
    std::vector<uint8_t> rgba;
    explicit operator bool() const { return !rgba.empty(); }
};

struct Sources {
    fs::path runner, imports, fallback;
};
Sources locate(const fs::path& plugin);
bool safe_component(std::string_view name);
Models discover(const fs::path& runner);
Catalog catalog(const Sources& sources);
bool saveFavorites(const Sources& sources, const Models& favorites);
RimList installedRims(const Sources& sources);
bool saveRims(const Sources& sources, const RimChoices& worn);
// The calling thread must have initialized COM.
// `rim/<library id>` returns the picture of a rim.
Image preview(const Sources& sources, std::string_view model, Angle angle = Angle::Quarter);
}
