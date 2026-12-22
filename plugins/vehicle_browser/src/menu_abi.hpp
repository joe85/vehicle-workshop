#pragma once
#include <vise.h>

namespace workshop {
// Append-only C ABI from sdk/examples/custom_menu_plugin.cpp. Keep unused slots
// in order. No trainer objects or C++ types cross the DLL boundary.
using Handle = uint64_t;
using Action = void (VISE_CALL*)(void*);
using Change = void (VISE_CALL*)(void*, int32_t);
using FloatChange = void (VISE_CALL*)(void*, float);
using Status = vise_status_t;
using Text = const char*;
struct Menu {
    uint32_t size;
    uint16_t abi_major, abi_minor;
    Status (VISE_CALL *register_submenu)(Text, Text, Text, Handle*);
    Status (VISE_CALL *unregister_submenu)(Handle);
    Status (VISE_CALL *register_action)(Text, Text, Text, Action, void*, Handle*);
    Status (VISE_CALL *register_toggle)(Text, Text, Text, int32_t, Change, void*, Handle*);
    Status (VISE_CALL *unregister_item)(Handle);
    Status (VISE_CALL *set_toggle_state)(Handle, int32_t);
    int32_t (VISE_CALL *is_menu_open)();
    Status (VISE_CALL *register_int)(Text, Text, Text, int32_t, int32_t, int32_t, int32_t, Change, void*, Handle*);
    Status (VISE_CALL *register_float)(Text, Text, Text, float, float, float, float, FloatChange, void*, Handle*);
    Status (VISE_CALL *register_list)(Text, Text, Text, const Text*, uint32_t, int32_t, Change, void*, Handle*);
    Status (VISE_CALL *register_header)(Text, Text, Handle*);
    Status (VISE_CALL *set_int)(Handle, int32_t);
    Status (VISE_CALL *set_float)(Handle, float);
    Status (VISE_CALL *set_list_index)(Handle, int32_t);
    Status (VISE_CALL *register_info)(Text, Text, Text, Handle*);
    Status (VISE_CALL *set_info_text)(Handle, Text);
    Status (VISE_CALL *set_label)(Handle, Text);
    Status (VISE_CALL *set_description)(Handle, Text);
    Status (VISE_CALL *set_visible)(Handle, int32_t);
};
using GetMenu = const Menu* (VISE_CALL*)();
using GetState = Status (VISE_CALL*)(char*, size_t, size_t*);

inline bool supported(const Menu* m) {
    return m && m->size >= offsetof(Menu, set_description) + sizeof(m->set_description)
        && m->abi_major == 1 && m->abi_minor >= 2 && m->register_submenu
        && m->unregister_submenu && m->register_action && m->unregister_item
        && m->register_int && m->set_int && m->register_info
        && m->set_info_text && m->set_label && m->set_description && m->is_menu_open;
}
}
