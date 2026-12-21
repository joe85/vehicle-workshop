#include "collection.hpp"

#include <windows.h>
#include <shlobj.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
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

std::string package(const fs::path& dir) {
    if (!ordinary(dir, true) || !ordinary(dir / "addon", true)) return {};
    auto data = read_file(dir / "rvr-package.ini", 256 * 1024);
    if (data.starts_with("\xef\xbb\xbf")) data.erase(0, 3);
    std::istringstream ini(std::move(data));
    std::string line, section, id;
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
        } else if (key == "name") {
            if (!id.empty() || !safe_component(value) || dir.filename() != fs::path(value)) return {};
            id = value;
        }
    }
    return hasFiles ? id : std::string{};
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

Models discover(const fs::path& runner) {
    Models ids;
    std::error_code ec;
    const auto root = runner / "mods/stream/vehicles";
    for (fs::directory_iterator it(root, fs::directory_options::skip_permission_denied, ec), end;
         !ec && it != end; it.increment(ec)) {
        auto id = package(it->path());
        if (!id.empty()) ids.push_back(std::move(id));
    }
    std::sort(ids.begin(), ids.end());
    ids.erase(std::unique(ids.begin(), ids.end()), ids.end());
    return ids;
}

Image preview(const Sources& sources, std::string_view model) {
    if (!safe_component(model)) return {};
    auto name = model;
    if (name.ends_with("_gta5")) name.remove_suffix(5);
    if (!safe_component(name)) return {};
    if (!sources.imports.empty()) {
        const auto dir = sources.imports / name;
        if (ordinary(dir, true)) {
            if (auto image = decode(dir / "preview.png")) return image;
            if (ordinary(dir / "preview", true)) {
                if (auto image = decode(dir / "preview/quarter-card.png")) return image;
            }
        }
    }
    if (!sources.fallback.empty()) return decode(sources.fallback / (std::string(model) + ".png"));
    return {};
}
}
