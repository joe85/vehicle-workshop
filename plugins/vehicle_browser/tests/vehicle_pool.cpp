#include "fixtures.hpp"
#include "vehicle_pool.hpp"
#include <vise.hpp>
#include <vector>

using namespace workshop::vehicle_pool;

// Optional local check against the 1.0.2.1 executable. Only read the three
// code spans into a data buffer. The mock host never installs a hook.
static void checkImage(const wchar_t* path) {
    std::ifstream file(path, std::ios::binary);
    CHECK(file.good());
    std::vector<uint8_t> image(0x0b06d000);
    for (auto rva : {uintptr_t(0x050cef40), allocation - 24, aggregate - 20}) {
        file.seekg(static_cast<std::streamoff>(rva - 0x1000 + 0x400));
        CHECK(file.read(reinterpret_cast<char*>(image.data() + rva), 32));
    }
    struct State {
        uint8_t* base;
        int registrations{};
        bool match{};
        std::string log;
    } state{image.data()};
    vise_host_api_v1 api{};
    api.size = sizeof api;
    api.ctx = &state;
    api.log = [](void* ctx, vise_log_level_t, vise_str_view_t msg) {
        static_cast<State*>(ctx)->log.assign(msg.data, msg.len);
    };
    api.query_capability = [](void*, vise_str_view_t key, int32_t* result) {
        *result = std::string_view(key.data, key.len) == "hooks";
        return VISE_OK;
    };
    api.target_image = [](void* ctx, vise_target_image_info_v1* out) {
        out->base_address = reinterpret_cast<uintptr_t>(static_cast<State*>(ctx)->base);
        out->build = vise::view("1.0.2.1");
        out->image_size = 0x0b06d000;
        out->coff_timestamp = 0x6af783d4;
        return VISE_OK;
    };
    api.register_hook = [](void* ctx, const vise_hook_desc_v1* desc, vise_handle_t*) {
        auto& s = *static_cast<State*>(ctx);
        ++s.registrations;
        s.match = desc->target_rva == 0x050cef40 && desc->expected_len >= 7 &&
            !std::memcmp(s.base + desc->target_rva, desc->expected, desc->expected_len);
        return VISE_ERR_ALREADY_REGISTERED;
    };
    for (auto offset : {allocation - 1, aggregate - 1, uintptr_t(0x0a4b9c40), uintptr_t(0x07c21ba0)}) {
        image[offset] ^= 1;
        start(&api);
        CHECK(!state.registrations);
        image[offset] ^= 1;
    }
    start(&api);
    CHECK(state.registrations == 1 && state.match);
    CHECK(state.log.find("unchanged") != std::string::npos);
    std::cout << "Verified the pool lookup and both consumers against the local game image.\n";
}

int wmain(int argc, wchar_t** argv) {
    CHECK(matches(allocation, vehicle, 1));
    CHECK(matches(aggregate, vehicle, 0));
    CHECK(!matches(allocation, vehicle, 0));
    CHECK(!matches(aggregate, vehicle, 1));
    CHECK(!matches(aggregate, 0x74599d94, 0));
    CHECK(!matches(allocation+1, vehicle, 1));
    CHECK(effective(0) == 0 && effective(1) == 1 && effective(UINT32_MAX) == UINT32_MAX);
    CHECK(effective(350) == 512 && effective(400) == 512);
    CHECK(effective(512) == 512 && effective(700) == 700);
    if (argc == 2) checkImage(argv[1]);
}
