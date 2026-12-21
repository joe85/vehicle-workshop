#pragma once
#include <windows.h>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>

namespace fs = std::filesystem;
#define CHECK(expr) do { if (!(expr)) throw std::runtime_error(std::string(__FILE__) + ":" + \
    std::to_string(__LINE__) + " failed: " #expr); } while (false)

struct Fixture {
    fs::path root = fs::temp_directory_path() / ("workshop-browser-" + std::to_string(GetCurrentProcessId())
                                                + "-" + std::to_string(GetTickCount64()));
    Fixture() { CHECK(fs::create_directory(root)); }
    ~Fixture() {
        std::error_code ec;
        fs::remove_all(root, ec);
    }
    fs::path package(const std::string& id, bool parked = false) {
        auto dir = root / (parked ? "mods/.workshop/vehicles" : "mods/stream/vehicles") / id;
        fs::create_directories(dir / "addon");
        std::ofstream(dir / "rvr-package.ini") << "[package]\nname = " << id
            << "\nclass = planes\n[files]\nbody.zft = hash\ninfo.zmt = hash\n";
        std::ofstream(dir / "addon/body.zft") << "fixture";
        std::ofstream(dir / "addon/info.zmt") << "fixture";
        return dir;
    }
};

// Complete RGBA PNGs, respectively 2x1 red, 1x1 green and 1025x1 white.
constexpr unsigned char red[]{
    137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,2,0,0,0,1,8,6,0,0,0,244,34,127,138,
    0,0,0,14,73,68,65,84,120,156,99,248,207,192,240,31,132,1,17,247,3,253,227,197,245,239,
    0,0,0,0,73,69,78,68,174,66,96,130};
constexpr unsigned char green[]{
    137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,8,6,0,0,0,31,21,196,137,
    0,0,0,13,73,68,65,84,120,156,99,96,248,207,240,31,0,4,1,1,255,113,235,71,229,
    0,0,0,0,73,69,78,68,174,66,96,130};
constexpr unsigned char wide[]{
    137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,4,1,0,0,0,1,8,6,0,0,0,175,204,183,11,
    0,0,0,26,73,68,65,84,120,156,237,193,1,1,0,0,0,1,32,255,79,51,68,149,2,0,0,0,23,6,79,28,244,
    222,0,10,82,181,0,0,0,0,73,69,78,68,174,66,96,130};

template<size_t N>
void png(const fs::path& path, const unsigned char (&bytes)[N]) {
    fs::create_directories(path.parent_path());
    CHECK(std::ofstream(path, std::ios::binary).write(reinterpret_cast<const char*>(bytes), N));
}
