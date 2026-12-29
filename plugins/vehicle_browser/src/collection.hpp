#pragma once
#include <cstdint>
#include <filesystem>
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
struct Catalog {
    std::vector<Car> cars;
    Models favorites;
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
// The calling thread must have initialized COM.
Image preview(const Sources& sources, std::string_view model, Angle angle = Angle::Quarter);
}
