#include "ttpf.h"
#include <cstddef>

// Both calls run under the same Rust mutex. Never let an exception cross the ABI.
extern "C" bool stock_open(const wchar_t *path) noexcept {
    try {
        ttpf::close();
        std::string reason;
        return ttpf::open(path, &reason);
    } catch (...) { return false; }
}

extern "C" bool stock_decode(uint64_t key, unsigned char *rgba, size_t capacity,
                             unsigned *width, unsigned *height) noexcept {
    try {
        ttpf::Picture pic;
        std::string reason;
        if (!ttpf::decode(key, &pic, 1, &reason) || pic.width <= 0 || pic.height <= 0 ||
            pic.bgra.size() != size_t(pic.width) * pic.height || pic.bgra.size() > capacity / 4)
            return false;
        *width = pic.width;
        *height = pic.height;
        for (uint32_t pixel : pic.bgra) {
            *rgba++ = (pixel >> 16) & 255;
            *rgba++ = (pixel >> 8) & 255;
            *rgba++ = pixel & 255;
            *rgba++ = pixel >> 24;
        }
        return true;
    } catch (...) { return false; }
}
