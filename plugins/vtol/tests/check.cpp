// Portable checks. Pass the game executable to also verify the function addresses.
#include "../src/vtol.hpp"
#include <cstdio>
#include <fstream>
#include <vector>

static int failures = 0;
#define CHECK(x) do { if (!(x)) { std::printf("FAIL line %d: %s\n", __LINE__, #x); ++failures; } } while (0)

struct FakeGame {
    bool vtol = true, vertical = true;
    std::uint32_t seen = 0;
    int writes = 0;
    bool hasVerticalFlight(std::uint32_t h) { seen = h; return vtol; }
    bool isVertical(std::uint32_t) { return vertical; }
    void setVertical(void*, bool v) { vertical = v; ++writes; }
};

static void executable(const char* path) {
    std::ifstream file(path, std::ios::binary);
    CHECK(file.good());
    auto read = [&](std::uint64_t offset, void* out, std::size_t n) {
        file.seekg(std::streamoff(offset));
        file.read(static_cast<char*>(out), std::streamsize(n));
        return bool(file);
    };
    std::uint32_t pe{}, size{};
    std::uint16_t count{}, optional{};
    CHECK(read(0x3c, &pe, 4) && read(pe + 6, &count, 2) && read(pe + 20, &optional, 2) && read(pe + 24 + 56, &size, 4));
    std::array<std::uint8_t, 16> bytes{};
    auto at = [&](std::uint32_t rva) -> const void* {
        bytes = {};
        for (int i = 0; i < count; ++i) {
            std::uint32_t s[4]{};  // VirtualSize, VirtualAddress, SizeOfRawData, PointerToRawData
            read(pe + 24 + optional + 40 * i + 8, s, sizeof(s));
            if (rva >= s[1] && rva + 16 <= s[1] + s[2]) read(std::uint64_t(rva) - s[1] + s[3], bytes.data(), 16);
        }
        return bytes.data();
    };
    CHECK(vtol::supported(size, at));
    CHECK(!vtol::supported(size + 0x1000, at));
    CHECK(!vtol::supported(size, [&](std::uint32_t rva) { return at(rva + 1); }));
    std::printf("checked %zu functions in the executable\n", vtol::functions.size());
}

int main(int argc, char** argv) {
    vtol::Press press;
    CHECK(!press.sample(true, true));    // held before we started
    CHECK(!press.sample(true, false));
    CHECK(press.sample(true, true));
    CHECK(!press.sample(true, true));    // still held
    CHECK(!press.sample(true, false));
    CHECK(!press.sample(false, true));   // game not focused
    CHECK(!press.sample(true, true));    // held across refocus

    std::vector<std::uint8_t> vehicle(0x400);
    const std::uint32_t handle = 0x40123;
    std::memcpy(vehicle.data() + vtol::ecsHandleOffset, &handle, 4);
    vehicle[vtol::vehicleTypeOffset] = vtol::planeType;
    FakeGame game;
    void* plane = vehicle.data();
    using vtol::Result;
    using A = vtol::StickAction;
    vtol::Stick stick;
    CHECK(stick.sample(true, true, plane, 0) == A::None);
    CHECK(stick.sample(true, false, nullptr, 20) == A::None);
    CHECK(stick.sample(true, true, plane, 100) == A::Start);
    CHECK(stick.sample(true, false, plane, 749) == A::Gear);
    CHECK(stick.sample(true, false, nullptr, 800) == A::None);
    CHECK(stick.sample(true, true, plane, 900) == A::Start);
    CHECK(stick.sample(true, true, plane, 1549) == A::Block);
    CHECK(stick.sample(true, true, plane, 1550) == A::Toggle);
    CHECK(stick.sample(true, true, plane, 3600) == A::Block);
    CHECK(stick.sample(true, false, plane, 3650) == A::None);
    CHECK(stick.sample(true, true, plane, 3700) == A::Start);
    CHECK(stick.sample(true, false, plane, 4351) == A::Toggle);
    CHECK(stick.sample(true, true, plane, 4400) == A::Start);
    CHECK(stick.sample(false, false, nullptr, 4500) == A::None);
    CHECK(stick.sample(true, true, plane, 5200) == A::None);
    CHECK(stick.sample(true, false, plane, 5300) == A::None);
    CHECK(stick.sample(true, true, plane, 5400) == A::Start);
    CHECK(stick.sample(true, false, &game, 5500) == A::None);
    CHECK(!stick.tracking());
    vtol::Switch mode;
    CHECK(mode.tick(game, plane, 1) == Result::None && game.writes == 0);
    // The game ignores the button: switch after the grace period, both ways.
    CHECK(mode.press(game, plane) == Result::None && mode.pending());
    CHECK(mode.tick(game, plane, 0.1) == Result::None && game.writes == 0);
    CHECK(mode.tick(game, plane, 0.2) == Result::Forward && !game.vertical);
    CHECK(!mode.pending() && game.seen == handle);
    CHECK(mode.press(game, plane) == Result::None);
    CHECK(mode.tick(game, plane, 0.3) == Result::Vertical && game.vertical && game.writes == 2);
    // The game handles the button: never switch it back.
    CHECK(mode.press(game, plane) == Result::None);
    game.vertical = false;
    CHECK(mode.tick(game, plane, 0.3) == Result::GameHandled && !game.vertical && game.writes == 2);
    // The player leaves before the grace period ends.
    CHECK(mode.press(game, plane) == Result::None);
    CHECK(mode.tick(game, nullptr, 1) == Result::None && !mode.pending() && game.writes == 2);
    CHECK(mode.press(game, nullptr) == Result::NotVtol && !mode.pending());
    game.vtol = false;                   // ordinary plane
    CHECK(mode.press(game, plane) == Result::NotVtol && !mode.pending());
    game.vtol = true;
    vehicle[vtol::vehicleTypeOffset] = 0;  // car
    CHECK(mode.press(game, plane) == Result::NotVtol && !mode.pending());
    CHECK(game.writes == 2);

    if (argc > 1) executable(argv[1]);
    std::puts(failures ? "FAILED" : "ok");
    return failures != 0;
}
