#include "menu_abi.hpp"
#include <cstring>

static const workshop::Menu* api;
static const char* json;

extern "C" {
VISE_PLUGIN_EXPORT void configure(const workshop::Menu* menu, const char* page) {
    api = menu;
    json = page;
}
VISE_PLUGIN_EXPORT const workshop::Menu* vise_menu_get_ext_v1() { return api; }
VISE_PLUGIN_EXPORT vise_status_t vise_menu_dev_state(char* out, size_t capacity, size_t* length) {
    if (!json) return VISE_ERR_UNAVAILABLE;
    *length = std::strlen(json);
    if (capacity <= *length) return VISE_ERR_OUT_OF_MEMORY;
    std::memcpy(out, json, *length + 1);
    return VISE_OK;
}
}
