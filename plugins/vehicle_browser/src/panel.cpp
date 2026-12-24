#include "panel.hpp"
#include <algorithm>
#include <cmath>

namespace workshop {
bool Panel::supported(const Draw& d) {
    return d.size >= offsetof(Draw, destroy_canvas) + sizeof(d.destroy_canvas)
        && d.create_canvas && d.update_canvas && d.draw_canvas && d.destroy_canvas
        && d.draw_rect && d.draw_text_px && d.measure_text_px;
}

void Panel::release(const Draw& d) {
    if (canvas_ && d.size >= offsetof(Draw, destroy_canvas) + sizeof(d.destroy_canvas)
        && d.destroy_canvas) {
        d.destroy_canvas(d.ctx, canvas_);
        canvas_ = 0;
    }
    invalidate();
}

void Panel::upload(const Draw& d, const Image& image) {
    if (!image) {
        state_ = Unavailable;
        return;
    }
    if (canvas_ && (width_ != image.width || height_ != image.height)) release(d);
    width_ = image.width;
    height_ = image.height;
    if (!canvas_) canvas_ = d.create_canvas(d.ctx, width_, height_);
    state_ = canvas_ && d.update_canvas(d.ctx, canvas_, image.rgba.data(),
        image.rgba.size(), width_ * 4) ? Ready : Unavailable;
}

void Panel::paint(const Draw& d, std::string_view model, std::string_view position) {
    if (!std::isfinite(d.viewport_width) || !std::isfinite(d.viewport_height)
        || d.viewport_width < 1 || d.viewport_height < 1) return;
    const float w = std::min(d.viewport_width * .46f, d.viewport_height * .72f);
    const float x = d.viewport_width * .955f - w, y = d.viewport_height * .075f;
    const float h = w * .5f, banner = w * .074f, pad = w * .024f;
    const float top = y + banner;
    auto rect = [&](float py, float height, float r, float g, float b, float a) {
        d.draw_rect(d.ctx, x, py, w, height, r, g, b, a, 0);
    };
    auto label = [&](float px, float cy, std::string_view text, int align, float maxWidth) {
        float size = w * .030f, tw{}, th{};
        const int weight = align == VISE_TEXT_ALIGN_LEFT ? VISE_TEXT_WEIGHT_SEMIBOLD : VISE_TEXT_WEIGHT_REGULAR;
        d.measure_text_px(d.ctx, view(text), size, weight, &tw, &th);
        if (tw > maxWidth) size *= maxWidth / tw;
        d.draw_text_px(d.ctx, px, cy - size * .5f, view(text), size, weight,
                       1, 1, 1, 1, align);
    };

    rect(y, banner, .055f, .22f, .52f, .98f);
    label(x + pad, y + banner / 2, model, VISE_TEXT_ALIGN_LEFT, w * .68f);
    label(x + w - pad, y + banner / 2, position, VISE_TEXT_ALIGN_RIGHT, w * .25f);
    rect(top, h, .025f, .031f, .045f, .94f);
    if (state_ == Ready) {
        const float scale = std::min(w / width_, h / height_);
        const float iw = width_ * scale, ih = height_ * scale;
        if (!d.draw_canvas(d.ctx, canvas_, x + (w - iw) / 2, top + (h - ih) / 2,
                           iw, ih, 1, 1, 1, 1)) state_ = Unavailable;
    }
    if (state_ != Ready) {
        label(x + w / 2, top + h / 2, state_ == Loading ? "Loading preview..." : "Preview unavailable",
              VISE_TEXT_ALIGN_CENTER, w - 2 * pad);
    }
}
}
