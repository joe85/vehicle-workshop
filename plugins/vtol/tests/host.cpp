// Exercise the actual ASI exports with a mock host, without running game code.
#include "../src/vtol.hpp"
#include <vise.h>
#include <windows.h>
#include <cstdio>
#include <memory>

#define CHECK(expr) do { if (!(expr)) { std::printf("Failed at line %d\n", __LINE__); return 1; } } while (0)

int wmain(int argc, wchar_t** argv) {
    CHECK(argc == 2);
    const auto mod = LoadLibraryW(argv[1]);
    CHECK(mod);
    const auto init = reinterpret_cast<vise_plugin_entry_fn>(GetProcAddress(mod, "vise_plugin_init"));
    const auto shutdown = reinterpret_cast<vise_plugin_shutdown_fn>(GetProcAddress(mod, "vise_plugin_shutdown"));
    CHECK(init && shutdown);
    struct State {
        vise_target_image_info_v1 image{};
        int ticks{};
        vise_hud_fn paint{};
        void* user{};
    } state;
    vise_host_api_v1 host{};
    host.size = sizeof(host);
    host.abi_major = VISE_ABI_MAJOR;
    host.abi_minor = VISE_ABI_MINOR;
    host.ctx = &state;
    host.register_tick = [](void* ctx, vise_tick_fn, void*, vise_handle_t* handle) {
        ++static_cast<State*>(ctx)->ticks;
        *handle = {1, 1};
        return VISE_OK;
    };
    host.unregister_tick = [](void* ctx, vise_handle_t) {
        --static_cast<State*>(ctx)->ticks;
        return VISE_OK;
    };
    host.register_hud = [](void* ctx, vise_hud_fn f, void* user, vise_handle_t* handle) {
        auto& state = *static_cast<State*>(ctx);
        state.paint = f;
        state.user = user;
        *handle = {2, 1};
        return VISE_OK;
    };
    host.unregister_hud = [](void* ctx, vise_handle_t) {
        static_cast<State*>(ctx)->paint = nullptr;
        return VISE_OK;
    };
    vise_plugin_info_v1 info{};
    CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
    host.target_image = [](void* ctx, vise_target_image_info_v1* dst) {
        if (dst->size != sizeof(*dst)) return VISE_ERR_INVALID_ARG;
        *dst = static_cast<State*>(ctx)->image;
        return VISE_OK;
    };
    CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
    auto bytes = std::make_unique_for_overwrite<std::uint8_t[]>(vtol::imageSize);
    for (const auto& fn : vtol::functions)
        std::memcpy(bytes.get() + fn.rva, fn.bytes.data(), fn.bytes.size());
    auto& img = state.image;
    img = {sizeof(img), 0x6AF783D4u, reinterpret_cast<std::uintptr_t>(bytes.get()),
           vtol::imageSize, {"1.0.2.1", 7}};
    --img.image_size;
    CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
    ++img.image_size;
    ++img.coff_timestamp;
    CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
    --img.coff_timestamp;
    img.build = {"1.0.2.2", 7};
    CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
    img.build = {"1.0.2.1", 7};
    for (const auto& fn : vtol::functions) {
        bytes[fn.rva] ^= 1;
        CHECK(init(&host, &info) == VISE_ERR_UNAVAILABLE);
        bytes[fn.rva] ^= 1;
    }
    CHECK(state.ticks == 0);
    CHECK(init(&host, &info) == VISE_OK && state.ticks == 1);
    CHECK(state.paint && state.user);
    vise_draw_api_v1 draw{};
    draw.size = sizeof(draw);
    state.paint(state.user, &draw);
    CHECK(init(&host, &info) == VISE_ERR_ALREADY_REGISTERED);
    shutdown(&host);
    CHECK(state.ticks == 0);
    CHECK(!state.paint);
    host.register_hud = nullptr;
    CHECK(init(&host, &info) == VISE_OK && state.ticks == 1);
    shutdown(&host);
    CHECK(!state.paint && state.ticks == 0);
    CHECK(FreeLibrary(mod));
    return 0;
}
