#pragma once
#include "collection.hpp"
#include <vise.h>

namespace workshop {
using Draw = vise_draw_api_v1;
inline vise_str_view_t view(std::string_view text) { return {text.data(), text.size()}; }

class Panel {
    uint32_t canvas_{}, width_{}, height_{};
    enum { Loading, Ready, Unavailable } state_ = Loading;
public:
    static bool supported(const Draw& d);
    void invalidate() { state_ = Loading; }
    void release(const Draw& d);
    void upload(const Draw& d, const Image& image);
    void paint(const Draw& d, std::string_view model, std::string_view position);
};
}
