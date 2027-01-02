#include "collection.hpp"

#include <windows.h>
#include <shlobj.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <winrt/Windows.Data.Json.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <algorithm>
#include <array>
#include <charconv>
#include <chrono>
#include <cmath>
#include <fstream>
#include <memory>
#include <sstream>

namespace workshop {
using Microsoft::WRL::ComPtr;

Sources locate(const fs::path& plugin) {
    Sources result;
    auto plugins = plugin.parent_path();
    // VISE may load a generation-stamped shadow copy during reload.
    if (plugins.filename() == L".vise-hot") plugins = plugins.parent_path();
    result.runner = plugins.parent_path();
    PWSTR local{};
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, KF_FLAG_DONT_VERIFY, nullptr, &local))) {
        std::unique_ptr<wchar_t, decltype(&CoTaskMemFree)> owned(local, CoTaskMemFree);
        result.imports = fs::path(local) / L"local.rageconv.workshop" / L"imports";
    }
    std::wstring path(32768, L'\0');
    auto n = GetEnvironmentVariableW(L"WORKSHOP_BROWSER_PREVIEWS", path.data(), DWORD(path.size()));
    if (n && n < path.size()) {
        path.resize(n);
        if (fs::path(path).is_absolute()) result.fallback = path;
    }
    return result;
}

bool safe_component(std::string_view name) {
    if (name.empty() || name.size() > 128 || name.front() == '.' || name.back() == '.') return false;
    for (char c : name) {
        if (!(c >= '0' && c <= '9') && !(c >= 'a' && c <= 'z') && !(c >= 'A' && c <= 'Z')
            && c != '_' && c != '-' && c != '.') return false;
    }
    std::string stem(name.substr(0, name.find('.')));
    for (char& c : stem) if (c >= 'A' && c <= 'Z') c = char(c + 'a' - 'A');
    if (stem == "con" || stem == "prn" || stem == "aux" || stem == "nul") return false;
    return !(stem.size() == 4 && (stem.starts_with("com") || stem.starts_with("lpt"))
             && stem[3] >= '0' && stem[3] <= '9');
}

namespace {
bool ordinary(const fs::path& path, bool directory = false) {
    const auto attr = GetFileAttributesW(path.c_str());
    return attr != INVALID_FILE_ATTRIBUTES && !(attr & FILE_ATTRIBUTE_REPARSE_POINT)
        && bool(attr & FILE_ATTRIBUTE_DIRECTORY) == directory;
}

std::string read_file(const fs::path& path, size_t limit) {
    if (!ordinary(path)) return {};
    std::ifstream file(path, std::ios::binary | std::ios::ate);
    const std::streamoff length = file.tellg();
    if (length <= 0 || size_t(length) > limit) return {};
    std::string bytes(size_t(length), '\0');
    if (!file.seekg(0).read(bytes.data(), length)) return {};
    return bytes;
}

std::string_view trim(std::string_view s) {
    constexpr auto spaces = " \r\t";
    const auto start = s.find_first_not_of(spaces);
    return start == s.npos ? std::string_view{} : s.substr(start, s.find_last_not_of(spaces) - start + 1);
}

uint64_t installTime(const fs::path& dir) {
    using namespace std::chrono;
    const auto data = read_file(dir / "rvr-installed.txt", 32);
    const auto stamp = trim(data);
    if (!stamp.empty()) {
        uint64_t ms{};
        const auto end = stamp.data() + stamp.size();
        const auto parsed = std::from_chars(stamp.data(), end, ms);
        const auto now = duration_cast<milliseconds>(system_clock::now().time_since_epoch()).count();
        if (parsed.ec == std::errc{} && parsed.ptr == end && ms && ms <= uint64_t(now)) return ms;
    }
    // Packages installed by older versions only have their folder creation date.
    WIN32_FILE_ATTRIBUTE_DATA info{};
    if (!GetFileAttributesExW(dir.c_str(), GetFileExInfoStandard, &info)) return 0;
    const auto created = info.ftCreationTime;
    const auto ticks = (uint64_t(created.dwHighDateTime) << 32) | created.dwLowDateTime;
    constexpr uint64_t epoch = 116444736000000000ULL; // FILETIME ticks at 1970-01-01
    return ticks > epoch ? (ticks - epoch) / 10000 : 0;
}

Car package(const fs::path& dir) {
    if (!ordinary(dir, true) || !ordinary(dir / "addon", true)) return {};
    auto data = read_file(dir / "rvr-package.ini", 256 * 1024);
    if (data.starts_with("\xef\xbb\xbf")) data.erase(0, 3);
    std::istringstream ini(std::move(data));
    std::string line, section, id, group, donor;
    Car car;
    bool hasFiles = false;
    while (std::getline(ini, line)) {
        auto s = trim(line);
        if (s.empty() || s.front() == ';' || s.front() == '#') continue;
        if (s.front() == '[') {
            if (s.back() != ']') return {};
            section = s;
            continue;
        }
        if (section != "[package]" && section != "[files]") continue;
        const auto eq = s.find('=');
        if (eq == s.npos) return {};
        auto key = trim(s.substr(0, eq)), value = trim(s.substr(eq + 1));
        if (section == "[files]") {
            if (!safe_component(key) || value.empty() || !ordinary(dir / "addon" / key)) return {};
            hasFiles = true;
        } else if (key=="class") group=value;
        else if (key=="template") donor=value;
        else if (key == "name") {
            if (!id.empty() || !safe_component(value) || dir.filename() != fs::path(value)) return {};
            id = value;
        }
    }
    if (!hasFiles || id.empty()) return {};
    car.id = id;
    car.installedAt = installTime(dir);
    // Donors approximate handling, so keep road cars in one broad category.
    if (group.starts_with("cars_") || group=="cars") car.category="Cars";
    else if (group=="motorbikes") car.category="Motorcycles";
    else if (group=="flyers" || group=="planes" || group=="helicopters" ||
             (group=="military" && donor=="lazer")) car.category="Aircraft";
    else if (group.starts_with("boats")) car.category="Boats";
    else if (group=="trucks") car.category="Trucks";
    else if (group=="military") car.category="Military";
    else if (group=="bicycles") car.category="Bicycles";
    return car;
}

void describe(Car& car, const fs::path& dir) {
    car.name = car.id.ends_with("_gta5") ? car.id.substr(0, car.id.size()-5) : car.id;
    const auto data = read_file(dir / "rvr-identifier.json", 8192);
    if (data.empty()) return;
    try {
        using namespace winrt::Windows::Data::Json;
        auto obj = JsonObject::Parse(winrt::to_hstring(data));
        auto field = [&](const wchar_t* key, std::string& target) {
            auto text = winrt::to_string(obj.GetNamedString(key, L""));
            if (!trim(text).empty() && text.size() <= 255 && text.find_first_of("\r\n\t\0", 0, 4) == text.npos)
                target = trim(text);
        };
        field(L"make", car.make);
        field(L"model", car.name);
    } catch (const winrt::hresult_error&) {
        // Identifiers are optional, including on older installations.
    }
}

// WIC can return success (and blank pixels) for a damaged IDAT stream.
// Check each PNG chunk, including its type and payload, before decoding.
uint32_t crc32(std::string_view bytes) {
    static constexpr auto table = [] {
        std::array<uint32_t, 256> values{};
        for (uint32_t i = 0; i < values.size(); ++i) {
            auto c = i;
            for (int bit = 0; bit < 8; ++bit) c = (c >> 1) ^ ((c & 1) ? 0xedb88320u : 0u);
            values[i] = c;
        }
        return values;
    }();
    uint32_t crc = 0xffffffffu;
    for (unsigned char b : bytes) crc = table[(crc ^ b) & 255] ^ (crc >> 8);
    return ~crc;
}

bool validPng(std::string_view bytes) {
    if (!bytes.starts_with("\x89PNG\r\n\x1a\n")) return false;
    bytes.remove_prefix(8);
    auto read32 = [](const char* p) {
        const auto* b = reinterpret_cast<const unsigned char*>(p);
        return uint32_t(b[0]) << 24 | uint32_t(b[1]) << 16 | uint32_t(b[2]) << 8 | b[3];
    };
    bool header = false, pixels = false;
    while (bytes.size() >= 12) {
        const size_t length = read32(bytes.data());
        if (length > bytes.size() - 12) return false;
        const auto type = bytes.substr(4, 4);
        if (!header) {
            if (type != "IHDR" || length != 13 || read32(bytes.data() + 8) > 1024
                || read32(bytes.data() + 12) > 1024) return false;
            header = true;
        } else if (type == "IHDR") return false;
        if (crc32(bytes.substr(4, length + 4)) != read32(bytes.data() + 8 + length)) return false;
        if (type == "IDAT" && length) pixels = true;
        if (type == "IEND") return pixels && !length && bytes.size() == 12;
        bytes.remove_prefix(length + 12);
    }
    return false;
}

Image decode(const fs::path& path) {
    auto data = read_file(path, 8 * 1024 * 1024);
    if (!validPng(data)) return {};

    ComPtr<IWICImagingFactory> factory;
    ComPtr<IWICStream> stream;
    ComPtr<IWICBitmapDecoder> decoder;
    ComPtr<IWICBitmapFrameDecode> frame;
    ComPtr<IWICFormatConverter> converter;
    UINT w{}, h{};
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&factory)))
        || FAILED(factory->CreateStream(&stream))
        || FAILED(stream->InitializeFromMemory(reinterpret_cast<BYTE*>(data.data()), DWORD(data.size())))
        || FAILED(factory->CreateDecoder(GUID_ContainerFormatPng, &GUID_VendorMicrosoft, &decoder))
        || FAILED(decoder->Initialize(stream.Get(), WICDecodeMetadataCacheOnDemand))
        || FAILED(decoder->GetFrame(0, &frame)) || FAILED(frame->GetSize(&w, &h))
        || !w || !h || w > 1024 || h > 1024
        || FAILED(factory->CreateFormatConverter(&converter))
        || FAILED(converter->Initialize(frame.Get(), GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom))) return {};
    Image image{w, h, std::vector<uint8_t>(w * h * 4)};
    if (FAILED(converter->CopyPixels(nullptr, w * 4, UINT(image.rgba.size()), image.rgba.data()))) return {};
    return image;
}
}

static std::vector<Car> installed(const fs::path& runner) {
    std::vector<Car> cars;
    std::error_code ec;
    const auto root = runner / "mods/stream/vehicles";
    for (fs::directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end;
         !ec && it != end; it.increment(ec)) {
        auto car = package(it->path());
        if (!car.id.empty()) cars.push_back(std::move(car));
    }
    // The trainer and pause menu share this order. Use a stable tie-break for batch installs.
    std::ranges::sort(cars, [](const Car& a, const Car& b) {
        if (a.installedAt != b.installedAt) return a.installedAt > b.installedAt;
        return a.id < b.id;
    });
    return cars;
}

Models discover(const fs::path& runner) {
    Models ids;
    for (auto& car : installed(runner)) ids.push_back(std::move(car.id));
    return ids;
}

PromptStyle promptStyle(const fs::path& runner) {
    // Match VODKA's startup selection, including an explicit auto override.
    auto lower=[](std::string_view value) {
        std::string text(trim(value));
        for (auto& c : text) if (c>='A' && c<='Z') c+='a'-'A';
        return text;
    };
    auto parse=[](const std::string& value) {
        if (value=="playstation" || value=="ps" || value=="dualsense") return PromptStyle::PlayStation;
        if (value=="keys" || value=="keycaps" || value=="keyboard" || value=="kb") return PromptStyle::Keys;
        if (value=="xbox") return PromptStyle::Xbox;
        return PromptStyle::Auto;
    };
    char mode[64]{};
    if (auto n=GetEnvironmentVariableA("LARP_PROMPTS",mode,sizeof(mode)); n && n<sizeof(mode)) {
        const auto value=lower(mode);
        if (value=="0" || value=="off" || value=="none") return PromptStyle::Xbox;
        const auto style=parse(value);
        if (style!=PromptStyle::Auto || value=="auto") return style;
    }
    auto file=runner/"bindings.ini";
    std::wstring path(32768,L'\0');
    if (auto n=GetEnvironmentVariableW(L"LARP_MNK_BINDINGS",path.data(),DWORD(path.size())); n && n<path.size()) {
        path.resize(n);
        if (fs::path(path).is_absolute()) file=path;
    }
    std::istringstream bindings(read_file(file,64*1024));
    PromptStyle selected=PromptStyle::Auto;
    for (std::string line; std::getline(bindings,line);) {
        auto text=std::string_view(line).substr(0,line.find_first_of("#;"));
        const auto eq=text.find('=');
        if (eq!=text.npos && lower(text.substr(0,eq))=="prompts") selected=parse(lower(text.substr(eq+1)));
    }
    return selected;
}

// Use the item ID the converter registered for this exact import. Donor
// defaults and the current slot on a newly created car can be different.
static void loadLiveries(Catalog& result, const fs::path& mods) {
    if (!ordinary(mods / "textures", true)) return;
    auto data = read_file(mods / "stream/rvr_generated/rvr-generated.txt", 16 * 1024 * 1024);
    if (data.empty()) return;
    using namespace winrt::Windows::Data::Json;
    JsonObject report{nullptr};
    if (!JsonObject::TryParse(winrt::to_hstring(data), report)) return;
    auto records = report.GetNamedObject(L"records", nullptr);
    auto textures = report.GetNamedObject(L"livery_textures", nullptr);
    if (!records || !textures) return;
    for (const auto& car : result.cars) {
        const auto key = winrt::to_hstring(car.id);
        if (!textures.HasKey(key)) continue;
        auto record = records.GetNamedObject(key, nullptr);
        if (!record) continue;
        auto wrap = record.GetNamedObject(L"livery", nullptr);
        if (!wrap) continue;
        const double item = wrap.GetNamedNumber(L"item", 0.0);
        if (item > 0 && item < UINT32_MAX && item == std::floor(item)
            && ordinary(mods / "textures" / ("rvr-" + car.id + "-wrap.dgtex")))
            result.liveries.emplace(car.id, static_cast<uint32_t>(item));
    }
}

Catalog catalog(const Sources& sources) {
    Catalog result;
    const auto root = sources.runner / "mods/stream/vehicles";
    result.cars = installed(sources.runner);
    for (auto& car : result.cars) describe(car, root / car.id);
    if (!sources.imports.empty()) {
        std::istringstream saved(read_file(sources.imports.parent_path() / "garage-favorites.txt", 256 * 1024));
        std::string id;
        while (saved >> id) if (safe_component(id)) result.favorites.push_back(id);
    }
    result.rims = installedRims(sources);
    try {
        loadLiveries(result, sources.runner / "mods");
    } catch (const winrt::hresult_error&) {
        // A malformed optional registry must not hide the vehicle list.
    }
    return result;
}

static bool replaceFile(const fs::path& file, const std::string& text) {
    auto temp = file;
    temp += L".tmp";
    std::ofstream out(temp, std::ios::trunc);
    out << text;
    out.close();
    return out && MoveFileExW(temp.c_str(), file.c_str(), MOVEFILE_REPLACE_EXISTING);
}

bool saveFavorites(const Sources& sources, const Models& favorites) {
    if (sources.imports.empty()) return false;
    std::string text;
    for (const auto& id : favorites) if (safe_component(id)) text += id + '\n';
    return replaceFile(sources.imports.parent_path() / "garage-favorites.txt", text);
}

bool saveRims(const Sources& sources, const RimChoices& worn) {
    if (sources.imports.empty()) return false;
    std::string text;
    for (const auto& [car, rim] : worn) if (safe_component(car) && safe_component(rim)) text += car + ' ' + rim + '\n';
    return replaceFile(sources.imports.parent_path() / "garage-rims.txt", text);
}

RimList installedRims(const Sources& sources) {
    RimList result;
    // Workshop writes this file next to the installed rims. See package/rims.rs.
    const auto data = read_file(sources.runner / "mods/stream/workshop-rims/rvr-rims-menu.json", 1024 * 1024);
    if (data.empty()) return result;
    try {
        using namespace winrt::Windows::Data::Json;
        const auto menu = JsonObject::Parse(winrt::to_hstring(data));
        for (const auto& value : menu.GetNamedArray(L"rims")) {
            const auto row = value.GetObject();
            Rim rim{winrt::to_string(row.GetNamedString(L"name")), winrt::to_string(row.GetNamedString(L"part")),
                    winrt::to_string(row.GetNamedString(L"id"))};
            if (!trim(rim.name).empty() && safe_component(rim.part) && safe_component(rim.id))
                result.rims.push_back(std::move(rim));
        }
        for (const auto& car : menu.GetNamedObject(L"cars")) {
            Models own;
            for (const auto& part : car.Value().GetArray()) own.push_back(winrt::to_string(part.GetString()));
            if (!own.empty() && own.size() <= 2) result.cars[winrt::to_string(car.Key())] = std::move(own);
        }
    } catch (const winrt::hresult_error&) {
        return {};
    }
    if (!sources.imports.empty()) {
        std::istringstream saved(read_file(sources.imports.parent_path() / "garage-rims.txt", 256 * 1024));
        std::string car, rim;
        while (saved >> car >> rim) if (safe_component(car) && safe_component(rim)) result.worn[car] = rim;
    }
    return result;
}

Image preview(const Sources& sources, std::string_view model, Angle angle) {
    if (model.starts_with("rim/")) {
        model.remove_prefix(4);
        if (!safe_component(model) || sources.imports.empty()) return {};
        return decode(sources.imports.parent_path() / "wheels" / (std::string(model) + ".png"));
    }
    if (!safe_component(model)) return {};
    auto name = model;
    if (name.ends_with("_gta5")) name.remove_suffix(5);
    if (!safe_component(name)) return {};
    const char* file = angle == Angle::Front ? "front-card.png"
        : angle == Angle::Side ? "side-card.png" : angle == Angle::Rear ? "rear-card.png" : "quarter-card.png";
    if (!sources.imports.empty()) {
        const auto dir = sources.imports / name;
        if (ordinary(dir, true)) {
            if (angle==Angle::Quarter) {
                if (auto image=decode(dir / "preview.png")) return image;
            }
            if (ordinary(dir / "preview", true)) {
                if (auto image=decode(dir / "preview" / file)) return image;
            }
        }
    }
    if (!sources.fallback.empty()) {
        const auto dir=sources.fallback / model;
        if (ordinary(dir,true)) {
            if (auto image=decode(dir / file)) return image;
        }
        if (angle==Angle::Quarter)
            return decode(sources.fallback / (std::string(model) + ".png"));
    }
    return {};
}
}
