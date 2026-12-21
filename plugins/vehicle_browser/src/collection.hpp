#pragma once
#include <cstdint>
#include <filesystem>
#include <string>
#include <vector>

namespace workshop {
namespace fs = std::filesystem;
using Models = std::vector<std::string>;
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
// The calling thread must have initialized COM.
Image preview(const Sources& sources, std::string_view model);
}
