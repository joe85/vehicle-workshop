#include "fixtures.hpp"
#include "collection.hpp"
#include <objbase.h>

using namespace workshop;

void fixtures() {
    Fixture f;
    SetEnvironmentVariableW(L"LARP_PROMPTS",nullptr);
    SetEnvironmentVariableW(L"LARP_MNK_BINDINGS",nullptr);
    CHECK(promptStyle(f.root)==PromptStyle::Auto);
    std::ofstream(f.root/"bindings.ini")<<"Prompts = playstation\n";
    CHECK(promptStyle(f.root)==PromptStyle::PlayStation);
    auto overridePath=f.root/"keys.ini";
    std::ofstream(overridePath)<<"prompts=KB # Test\n";
    SetEnvironmentVariableW(L"LARP_MNK_BINDINGS",overridePath.c_str());
    CHECK(promptStyle(f.root)==PromptStyle::Keys);
    SetEnvironmentVariableW(L"LARP_PROMPTS",L"xbox");
    CHECK(promptStyle(f.root)==PromptStyle::Xbox);
    SetEnvironmentVariableW(L"LARP_PROMPTS",L"auto");
    CHECK(promptStyle(f.root)==PromptStyle::Auto);
    SetEnvironmentVariableW(L"LARP_PROMPTS",nullptr);
    SetEnvironmentVariableW(L"LARP_MNK_BINDINGS",nullptr);
    CHECK(locate(f.root / "plugins/workshop-browser.asi").runner == f.root);
    CHECK(locate(f.root / "plugins/.vise-hot/workshop-browser.5.123.asi").runner == f.root);
    Sources s{f.root, f.root / "imports", f.root / "moved"};
    CHECK(discover(f.root).empty());
    f.package("parked_gta5", true);
    fs::remove(f.package("missing") / "addon/info.zmt");
    fs::remove(f.package("no_ini") / "rvr-package.ini");
    std::ofstream(f.package("wrong") / "rvr-package.ini")
        << "[package]\nname=other\n[files]\nbody.zft=x\n";
    std::ofstream(f.package("empty") / "rvr-package.ini") << "[package]\nname=empty\n[files]\n";
    std::ofstream(f.package("escape") / "rvr-package.ini", std::ios::app) << "../rvr-package.ini=x\n";
    f.package("bad id");
    png(s.imports / "only_imported/preview.png", red);
    CHECK(discover(f.root).empty());
    for (auto name : {"", "..", ".a", "a.", "a/b", "abc\\foo", "NUL", "COM1.png", "prn",
                      "f:stream", "a b", "LPT0", "c:\\drive", "aux.png"}) CHECK(!safe_component(name));
    CHECK(!safe_component(std::string(129, 'a')));

    const auto zero = f.package("zero");
    const auto other = f.package("a_b_gta5_gta5");
    CHECK(catalog(s).cars.front().installedAt > 0);
    std::ofstream(zero / "rvr-installed.txt") << "2000";
    std::ofstream(other / "rvr-installed.txt") << "1000";
    CHECK((discover(f.root) == Models{"zero", "a_b_gta5_gta5"}));
    std::ofstream(other / "rvr-installed.txt") << "invalid";
    CHECK(catalog(s).cars.front().installedAt > 2000);
    std::ofstream(other / "rvr-installed.txt") << "2000";
    CHECK((discover(f.root) == Models{"a_b_gta5_gta5", "zero"}));
    const auto dir = s.imports / "a_b_gta5";
    constexpr auto id = "a_b_gta5_gta5";
    const auto report = f.root / "mods/stream/rvr_generated/rvr-generated.txt";
    fs::create_directories(report.parent_path());
    std::ofstream(report) << R"({"records":{"zero":{"livery":{"item":3907941502}}},"livery_textures":{"zero":"digest"}})";
    CHECK(catalog(s).liveries.empty());
    fs::create_directories(f.root / "mods/textures");
    std::ofstream(f.root / "mods/textures/rvr-zero-wrap.dgtex") << "test";
    const auto wraps = catalog(s).liveries;
    CHECK(wraps.size() == 1 && wraps.at("zero") == 3907941502u);
    std::ofstream(report) << R"({"records":{"zero":{"livery":{"item":1.2}}},"livery_textures":{"zero":"digest"}})";
    CHECK(catalog(s).liveries.empty());
    std::ofstream(report) << "bad";
    CHECK(catalog(s).cars.size() == 2 && catalog(s).liveries.empty());
    CHECK(!preview(s, id));
    png(s.fallback / "a_b_gta5_gta5.png", green);
    CHECK(preview(s, id).width == 1);
    png(dir / "preview/quarter-card.png", red);
    CHECK(preview(s, id).width == 2);
    png(dir / "preview.png", green);
    auto image = preview(s, id);
    CHECK(image.width == 1 && image.height == 1 && image.rgba == std::vector<uint8_t>({0,255,0,255}));
    std::ofstream(dir / "preview.png") << "corrupt";
    CHECK(preview(s, id).width == 2);
    png(s.imports / "zero/preview.png", wide);
    CHECK(!preview(s, "zero"));
    auto broken = s.imports / "zero/preview.png";
    png(broken, red);
    std::fstream(broken, std::ios::binary | std::ios::in | std::ios::out).seekp(41).put(0);
    CHECK(!preview(s, "zero"));
    CHECK(!preview(s, "../a_b_gta5_gta5"));
    CHECK(!preview(s, "NUL_gta5"));
    CHECK(!preview(s, "_gta5"));

    // The rims list, the saved choices and the library pictures. The app folder is the one above the imports.
    CHECK(installedRims(s).rims.empty());
    const auto menu = f.root / "mods/stream/workshop-rims/rvr-rims-menu.json";
    fs::create_directories(menu.parent_path());
    std::ofstream(menu, std::ios::binary) << R"({"rims":[{"name":"BBS 18\" \u00fc","part":"rim_ws_bbs","id":"bbs"},)"
        R"({"name":"Bad","part":"../x","id":"x"}],"cars":{"zero":["rim_zero","rim_zero_rear"],"none":[]}})";
    auto rims = catalog(s).rims;
    CHECK(rims.rims.size() == 1 && rims.rims[0].name == "BBS 18\" \xc3\xbc" && rims.rims[0].part == "rim_ws_bbs");
    CHECK(rims.cars.size() == 1 && (rims.cars["zero"] == Models{"rim_zero", "rim_zero_rear"}) && rims.worn.empty());
    CHECK(saveRims(s, {{"zero", "rim_ws_bbs"}, {"../bad", "x"}}));
    CHECK((installedRims(s).worn == RimChoices{{"zero", "rim_ws_bbs"}}));
    CHECK(saveFavorites(s, {"zero"}) && catalog(s).favorites == Models{"zero"});
    CHECK(!preview(s, "rim/bbs"));
    png(f.root / "wheels/bbs.png", red);
    CHECK(preview(s, "rim/bbs").width == 2 && !preview(s, "rim/../imports/zero"));
    for (auto text : {"", "{", "[]", R"({"rims":[{"name":1}],"cars":{}})", R"({"rims":[]})"}) {
        std::ofstream(menu, std::ios::binary | std::ios::trunc) << text;
        CHECK(installedRims(s).rims.empty());
    }
    for (int i = 0; i < 130; ++i) f.package("test_" + std::to_string(i));
    CHECK(discover(f.root).size() == 132);
    std::cout << "Discovery, path and PNG checks passed\n";
}

int wmain(int argc, wchar_t** argv) try {
    CHECK(SUCCEEDED(CoInitializeEx(nullptr, COINIT_MULTITHREADED)));
    if (argc == 1) {
        fixtures();
    } else {
        CHECK(argc >= 2 && argc <= 4);
        auto s = locate(fs::path(argv[1]) / "plugins/workshop-browser.asi");
        s.fallback.clear();
        if (argc >= 3) s.imports = argv[2];
        if (argc == 4) s.fallback = argv[3];
        const auto ids = discover(s.runner);
        size_t ok = 0;
        for (const auto& id : ids) {
            const auto image = preview(s, id);
            if (image) ++ok;
            std::cout << id << " " << image.width << "x" << image.height << "\n";
        }
        std::cout << "Decoded " << ok << "/" << ids.size() << "\n";
        CHECK(!ids.empty() && ids.size() == ok);
    }
    CoUninitialize();
    return 0;
} catch (const std::exception& e) {
    std::cerr << e.what() << "\n";
    return 1;
}
