#include "fixtures.hpp"
#include "plugin_menu_registry.hpp"
#include "menu_abi.hpp"
#include "shortcut.hpp"
#include "spawn.hpp"
#include "rims.hpp"
#include <vise_game.hpp>
#include <bit>
#include <chrono>
#include <cmath>
#include <map>

using namespace vise_menu;
auto& registry = global_plugin_menu_registry();
constexpr auto id = "vehicle_workshop";
constexpr auto here = R"({"ok":true,"menu_open":true,"search_active":false,"current_page":"ext_vehicle_workshop","live_hover_previews":false})";
constexpr auto away = R"({"ok":true,"menu_open":true,"search_active":false,"current_page":"extensions","live_hover_previews":false})";

template<typename Fn>
Fn symbol(HMODULE dll, const char* name) {
    auto address = GetProcAddress(dll, name);
    CHECK(address);
    return std::bit_cast<Fn>(address);
}

ExtItemSnapshot row(std::string_view label) {
    for (auto& item : registry.snapshot_items(id)) if (item.label == label) return item;
    return {};
}

void action(const char* label) { CHECK(registry.invoke_action(row(label).handle)); }
ExtItemSnapshot selector() {
    const auto rows = registry.snapshot_items(id);
    if (rows.empty() || rows.front().kind != ExtItemKind::Int) return {};
    return rows.front();
}
void selectVehicle(int index) {
    auto h = selector().handle;
    CHECK(registry.set_int(h, index + 1) == VISE_OK);
    CHECK(registry.notify_int(h, index + 1));
}

struct Host {
    vise_pause_entry_desc_v1 pause{};
    bool paused{}, ownsPage{}, legacy{};
    int attempts{};
    vise_tick_fn tick{};
    vise_hud_fn render{};
    void* user{};
    vise_host_api_v1 api{};
    vise_draw_api_v1 draw{};
    uint32_t width{}, height{};
    int created{}, uploaded{}, drawn{}, destroyed{};
    bool valid = true, unavailable{}, uploadedRed{};
    std::string selected;
    int rectangles{}, labels{}, requests{}, creates{}, releases{}, nativeCalls{};
    int result = 1;
    bool loaded = true, inTick = false;
    uint64_t requested{};
    uint64_t playerGeneration = 7;
    std::string log;
    int sets{}, destroyedSets{}, warps{}, vehicles = 1;
    int unlocks{}, keys{}, neverUnlocks{}, hotwires{}, owned{}, notStolen{}, ignitions{};
    bool stolen{};
    bool occupied{}, seated{}, lookupFailed{}, road{}, wet{};
    int grounded{}, hiddenCars{}, restoredCars{};
    bool highDetail=true;
    uint32_t livery{};
    uint32_t selectedWrap{};
    int liveryRequests{}, wrapsAdded{};
    uint32_t tracker{0x8bc8be8d};
    int trackerRemovals{};
    bool visible=true;
    int alpha=255;
    float sparkle{};
    int lights{};
    int layers{}, removed{}, moved{};
    std::array<uint64_t,5> objects{};
    bool wetFront{}, steep{}, badBounds{};

    vise_status_t invoke(uint64_t native, vise_native_ctx_v1& call) {
        using namespace vise::natives;
        ++nativeCalls;
        valid &= inTick;
        call.return_count = 1;
        call.returns[0] = 1;
        if (native==PED::IS_PED_IN_ANY_VEHICLE) {
            call.returns[0]=0;
            return VISE_OK;
        }
        if (native==MISC::_FORCE_LIGHTNING_STRIKE_AT_COORDS || native==FIRE::ADD_EXPLOSION) valid=false;
        if (layers) {
            // Exercise world rendering independently of the vehicle streaming mock.
            using vise::game::model_hash64;
            if (native==STREAMING::IS_MODEL_VALID) {
                call.returns[0]=layers==5 || layers==1 || call.args[0]==model_hash64("vw_sparkshaft0")
                    || call.args[0]==model_hash64("vw_sparkshaft1");
            } else if (native==STREAMING::REQUEST_MODEL) {
                if (requests==2) valid &= call.args[0]==model_hash64("vw_0b14a13458ee9bf5_0");
                ++requests;
            } else if (native==0x5649534543524F31ull) {
                objects.at(creates++)=call.args[0];
            } else if (native==OBJECT::GET_CLOSEST_OBJECT_OF_TYPE) {
                call.return_count=2;
                call.returns[0]=call.returns[1]=0;
                for (int i=0;i<creates;++i) if (objects[i]==call.args[3]) call.returns[0]=i+1;
            } else if (native==ENTITY::GET_ENTITY_MODEL) {
                call.returns[0]=objects.at(call.args[0]-1);
            } else if (native==ENTITY::SET_ENTITY_COORDS_NO_OFFSET) ++moved;
            else if (native==ENTITY::SET_ENTITY_COLLISION) valid &= call.args[2]==0;
            else if (native==OBJECT::DELETE_OBJECT) ++removed;
            else if (native==STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED) ++releases;
            else if (native==GRAPHICS::GET_SCREEN_COORD_FROM_WORLD_COORD) valid=false;
            return VISE_OK;
        }
        if (native == MISC::_GET_PAUSE_STATE_FLAGS) {
            call.returns[0] = paused;
        } else if (native == PLAYER::PLAYER_PED_ID) {
            call.return_count = 2;
            call.returns[1] = playerGeneration;
        } else if (native == STREAMING::IS_MODEL_VALID || native == STREAMING::IS_MODEL_A_VEHICLE) {
            valid &= call.arg_count == 1;
            if (call.args[0]==vise::game::model_hash64("vw_sparkshaft0") ||
                call.args[0]==vise::game::model_hash64("vw_forked_lightning") ||
                call.args[0]==vise::game::model_hash64("vw_strike_embers")) call.returns[0]=0;
        } else if (native == STREAMING::REQUEST_MODEL) {
            requested = call.args[0];
            ++requests;
        } else if (native == STREAMING::HAS_MODEL_LOADED) {
#ifdef WORKSHOP_RESPAWN_TRACE
            // One diagnostic probe precedes the request, including on a model switch.
            if (requests != releases)
#endif
            valid &= requested == call.args[0];
            call.returns[0] = loaded;
        } else if (native == ENTITY::GET_ENTITY_COORDS) {
            valid &= call.arg_count == 3 && call.args[2] == 1;
            vise::NativeCall pos;
            if (call.args[0] == 1) {
                valid &= call.args[1] == playerGeneration;
                pos.push_vec3({10, 20, 30});
            } else {
                valid &= call.args[0] == 42;
                pos.push_vec3({10, 28, 52}); // large aircraft above spawn point
            }
            call.return_count = 2;
            call.returns[0] = pos.ctx.args[0];
            call.returns[1] = pos.ctx.args[1];
        } else if (native == ENTITY::GET_ENTITY_HEADING) {
            call.returns[0] = 0;
        } else if (native == VEHICLE::IS_THIS_MODEL_A_CAR || native == VEHICLE::IS_THIS_MODEL_A_BIKE ||
                   native == VEHICLE::IS_THIS_MODEL_A_BICYCLE || native == VEHICLE::IS_THIS_MODEL_A_QUADBIKE) {
            call.returns[0]=road;
        } else if (native == MISC::GET_MODEL_DIMENSIONS) {
            valid &= call.arg_count==3 && call.args[0]==requested;
            reinterpret_cast<float*>(call.args[1])[2]=badBounds ? 0.f : -.45f;
            reinterpret_cast<float*>(call.args[2])[2]=1.f;
        } else if (native == MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD) {
            valid &= call.arg_count==4;
            *reinterpret_cast<float*>(call.args[2])=29.f;
            reinterpret_cast<float*>(call.args[3])[2]=steep ? .1f : 1.f;
        } else if (native == WATER::GET_WATER_HEIGHT_NO_WAVES) {
            *reinterpret_cast<float*>(call.args[2])=30.f;
            // Only the front axle of the first candidate crosses the waterline.
            vise::NativeCall front;
            front.push_vec3({10,28.6f,33});
            call.returns[0]=wet || (wetFront && call.args[0]==front.ctx.args[0]);
        } else if (native == VEHICLE::REQUEST_VEHICLE_HIGH_DETAIL_MODEL || native == VEHICLE::IS_VEHICLE_HIGH_DETAIL) {
            valid &= call.arg_count==2 && call.args[0]==42 && call.args[1]==102;
            call.returns[0]=highDetail;
        } else if (native == VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE) {
            valid &= call.arg_count == 3 && call.args[0] == 42 && call.args[1] == 102;
            const bool tracking = call.args[2] == vise::game::joaat32("tracker");
            valid &= tracking || call.args[2] == vise::game::joaat32("livery");
            call.returns[0] = tracking ? tracker : livery;
        } else if (native == VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE) {
            valid &= call.arg_count == 3 && call.args[0] == 42 && call.args[1] == 102;
            const auto item = uint32_t(call.args[2]);
            valid &= item == tracker || item == 0x8bc8be8d || item == 0x3a402c7e ||
                     item == 0xbcd8a25f || item == 0x2147f71c || item == 0x6cfddd3e || item == 0x8c570222;
            if (tracker && item == tracker) { tracker = 0; ++trackerRemovals; }
        } else if (native == VEHICLE::_GET_VEHICLE_MOD_ITEM_SLOT) {
            valid &= call.arg_count == 1 && call.args[0] != 0;
            call.returns[0] = call.args[0] == selectedWrap ? vise::game::joaat32("livery") : 0;
        } else if (native == VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE) {
            valid &= call.arg_count == 4 && call.args[0] == 42 && call.args[1] == 102
                && selectedWrap && call.args[2] == selectedWrap && !call.args[3];
            ++wrapsAdded;
            livery = selectedWrap;
        } else if (native == VEHICLE::_PRELOAD_MOD_ITEM_ASSET) {
            valid &= call.arg_count == 1 && call.args[0] != 0 && call.args[0] == livery;
            ++liveryRequests;
        } else if (native == ENTITY::SET_ENTITY_VISIBLE) {
            valid &= call.arg_count==3 && call.args[0]==42 && call.args[1]==102;
            visible=call.args[2]!=0;
        } else if (native == ENTITY::SET_ENTITY_ALPHA) {
            valid &= call.arg_count==4 && call.args[0]==42 && call.args[1]==102 && call.args[2]<=255;
            alpha=int(call.args[2]);
            if (!alpha) ++hiddenCars;
        } else if (native == ENTITY::RESET_ENTITY_ALPHA) {
            valid &= call.arg_count==2 && call.args[0]==42 && call.args[1]==102;
            ++restoredCars;
            alpha=255;
        } else if (native == GRAPHICS::DRAW_LIGHT_WITH_RANGE) {
            ++lights;
            valid &= call.arg_count==7;
        } else if (native == GRAPHICS::GET_SCREEN_COORD_FROM_WORLD_COORD) {
            valid &= call.arg_count==4;
            *reinterpret_cast<float*>(call.args[2])=.5f;
            *reinterpret_cast<float*>(call.args[3])=.5f;
        } else if (native == VEHICLE::SET_VEHICLE_ON_GROUND_PROPERLY) {
            valid &= call.arg_count==5 && call.args[0]==42 && call.args[1]==102;
            ++grounded;
        } else if (native == 0x5649534543525631ULL) {
            vise::NativeCall expected;
            expected.push_vec3({wetFront ? 14.f : 10.f, wetFront ? 27.f : 28.f, road ? 29.5f : 30.5f});
            valid &= loaded && call.arg_count == 4 && requested == call.args[0]
                && call.args[1] == expected.ctx.args[0] && call.args[2] == expected.ctx.args[1]
                && call.args[3] == 0;
            ++creates;
            call.returns[0] = uint32_t(result);
        } else if (native == ITEMSETS::CREATE_ITEMSET) {
            valid &= sets == destroyedSets;
            ++sets;
            call.returns[0] = 91;
        } else if (native == ITEMSETS::IS_ITEMSET_VALID || native == ITEMSETS::DESTROY_ITEMSET) {
            valid &= call.args[0] == 91;
            if (native == ITEMSETS::DESTROY_ITEMSET) ++destroyedSets;
        } else if (native == ENTITY::_GET_ENTITIES_NEAR_POINT) {
            valid &= call.arg_count == 5 && call.args[3] == 91 && call.args[4] == 2;
            if (lookupFailed) return VISE_ERR_UNAVAILABLE;
            call.returns[0] = vehicles;
        } else if (native == ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET) {
            valid &= call.args[1] == 91 && call.args[0] < uint64_t(vehicles);
            call.returns[0] = call.args[0] + 100;
        } else if (native == MISC::_GET_VEHICLE_FROM_INDEXED_ITEM) {
            call.return_count = 2;
            call.returns[0] = 42;
            call.returns[1] = call.args[0]; // same low lane, different generations
        } else if (native == ENTITY::DOES_ENTITY_EXIST || native == ENTITY::GET_ENTITY_MODEL) {
            valid &= call.args[0] == 42 && call.args[1] != 100;
            if (native == ENTITY::GET_ENTITY_MODEL)
                call.returns[0] = call.args[1] == 101 ? requested + 1 : requested;
        } else if (native == VEHICLE::GET_PED_IN_VEHICLE_SEAT) {
            valid &= call.arg_count == 3 && call.args[0] == 42 && call.args[1] == 102
                && int32_t(call.args[2]) == -1;
            call.return_count = 2;
            call.returns[0] = seated ? 1 : occupied ? 9 : 0;
            call.returns[1] = seated ? playerGeneration : 0;
        } else if (native == VEHICLE::SET_VEHICLE_ENGINE_ON) {
            valid &= seated && call.arg_count == 5 && call.args[0] == 42 && call.args[1] == 102;
            valid &= call.args[2] && call.args[3] && !call.args[4];
            ++ignitions;
            stolen = true;
        } else if (native == VEHICLE::IS_VEHICLE_STOLEN) {
            call.returns[0] = stolen;
        } else if (native == VEHICLE::SET_VEHICLE_DOORS_LOCKED ||
                   native == VEHICLE::_SET_VEHICLE_NEEDS_KEYS ||
                   native == VEHICLE::_SET_VEHICLE_NEVER_UNLOCKS ||
                   native == VEHICLE::SET_VEHICLE_NEEDS_TO_BE_HOTWIRED ||
                   native == VEHICLE::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER ||
                   native == VEHICLE::SET_VEHICLE_IS_STOLEN) {
            valid &= call.arg_count == 3 && call.args[0] == 42 && call.args[1] == 102;
            valid &= call.args[2] == uint64_t(native == VEHICLE::SET_VEHICLE_DOORS_LOCKED ||
                                               native == VEHICLE::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER);
            if (native == VEHICLE::SET_VEHICLE_DOORS_LOCKED) ++unlocks;
            if (native == VEHICLE::_SET_VEHICLE_NEEDS_KEYS) ++keys;
            if (native == VEHICLE::_SET_VEHICLE_NEVER_UNLOCKS) ++neverUnlocks;
            if (native == VEHICLE::SET_VEHICLE_NEEDS_TO_BE_HOTWIRED) ++hotwires;
            if (native == VEHICLE::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER) ++owned;
            if (native == VEHICLE::SET_VEHICLE_IS_STOLEN) {
                ++notStolen;
                stolen = false;
            }
        } else if (native == TASK::TASK_WARP_PED_INTO_VEHICLE) {
            valid &= hotwires > 0 && owned <= notStolen && hotwires == keys;
            valid &= call.arg_count == 5 && call.args[0] == 1 && call.args[1] == playerGeneration
                && call.args[2] == 42 && call.args[3] == 102 && int32_t(call.args[4]) == -1;
            ++warps;
        } else if (native == STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED) {
            valid &= call.args[0] == requested;
            ++releases;
        } else valid = false;
        return VISE_OK;
    }

    Host() {
        api.size = sizeof(api);
        api.abi_major = VISE_ABI_MAJOR;
        api.abi_minor = VISE_ABI_MINOR;
        api.ctx = this;
        api.log = [](void* ctx, vise_log_level_t, vise_str_view_t msg) {
            static_cast<Host*>(ctx)->log.append(msg.data, msg.len).push_back('\n');
        };
        api.query_capability = [](void*, vise_str_view_t key, int32_t* present) {
            std::string_view name(key.data,key.len);
            *present = name=="natives" || name=="pause_menu";
            return VISE_OK;
        };
        api.register_pause_entry = [](void* ctx, const vise_pause_entry_desc_v1* desc, vise_handle_t* row) {
            auto& self=*static_cast<Host*>(ctx);
            ++self.attempts;
            if (self.legacy && desc->flags) return VISE_ERR_INVALID_ARG;
            self.valid &= desc->flags==(self.legacy?0u:1u) && desc->on_select && desc->on_command &&
                std::string_view(desc->label.data,desc->label.len)=="Vehicle Workshop";
            self.pause=*desc;
            *row={3,1};
            return VISE_OK;
        };
        api.unregister_pause_entry = [](void* ctx, vise_handle_t row) {
            auto& self=*static_cast<Host*>(ctx);
            self.valid &= row.id==3 && self.pause.on_select;
            self.pause={};
            return VISE_OK;
        };
        api.set_pause_page_active = [](void* ctx,vise_handle_t row,int32_t active) {
            auto& self=*static_cast<Host*>(ctx);
            self.valid &= row.id==3;
            self.ownsPage=active!=0;
            return VISE_OK;
        };
        api.return_to_pause_entry = [](void* ctx,vise_handle_t) {
            static_cast<Host*>(ctx)->ownsPage=false;
            return VISE_OK;
        };
        api.invoke_native = [](void* ctx, uint64_t native, vise_native_ctx_v1* call) {
            return static_cast<Host*>(ctx)->invoke(native, *call);
        };
        api.register_tick = [](void* ctx, vise_tick_fn f, void* u, vise_handle_t* h) {
            auto& self = *static_cast<Host*>(ctx);
            self.tick = f;
            self.user = u;
            *h = {1, 1};
            return VISE_OK;
        };
        api.register_hud = [](void* ctx, vise_hud_fn f, void* u, vise_handle_t* h) {
            auto& self = *static_cast<Host*>(ctx);
            self.render = f;
            self.valid &= self.user == u;
            *h = {2, 1};
            return VISE_OK;
        };
        api.unregister_tick = [](void* ctx, vise_handle_t) {
            static_cast<Host*>(ctx)->tick = nullptr;
            return VISE_OK;
        };
        api.unregister_hud = [](void* ctx, vise_handle_t) {
            static_cast<Host*>(ctx)->render = nullptr;
            return VISE_OK;
        };
        draw.size = sizeof(draw);
        draw.viewport_width = 1920;
        draw.viewport_height = 1080;
        draw.ctx = this;
        draw.create_canvas = [](void* ctx, uint32_t w, uint32_t h) {
            auto& self = *static_cast<Host*>(ctx);
            self.width = w;
            self.height = h;
            return uint32_t(++self.created);
        };
        draw.destroy_canvas = [](void* ctx, uint32_t canvas) {
            auto& self = *static_cast<Host*>(ctx);
            self.valid &= uint32_t(self.created) == canvas;
            ++self.destroyed;
        };
        draw.update_canvas = [](void* ctx, uint32_t canvas, const uint8_t* data, size_t bytes, uint32_t stride) {
            auto& self = *static_cast<Host*>(ctx);
            self.valid &= canvas == uint32_t(self.created) && stride == self.width * 4
                && bytes == stride * self.height && data && data[3] == 255;
            self.uploadedRed = data && data[0] == 255;
            ++self.uploaded;
            return 1;
        };
        draw.draw_canvas = [](void* ctx, uint32_t canvas, float x, float y, float w, float h,
                              float, float, float, float) {
            auto& self = *static_cast<Host*>(ctx);
            self.valid &= canvas == uint32_t(self.created) && x > 480 && y > 0
                && x + w <= self.draw.viewport_width && y + h <= self.draw.viewport_height
                && std::abs(w / h - float(self.width) / self.height) < .001f;
            ++self.drawn;
            return 1;
        };
        draw.draw_rect = [](void* ctx, float, float, float, float, float, float, float, float opacity, float) {
            if (!static_cast<Host*>(ctx)->rectangles) static_cast<Host*>(ctx)->sparkle=opacity;
            ++static_cast<Host*>(ctx)->rectangles;
        };
        draw.draw_text_px = [](void* ctx, float, float, vise_str_view_t text, float, int32_t,
                               float, float, float, float, int32_t align) {
            auto& self = *static_cast<Host*>(ctx);
            std::string_view s(text.data, text.len);
            if (s == "Preview unavailable") self.unavailable = true;
            if (align == VISE_TEXT_ALIGN_LEFT) self.selected = s;
            ++self.labels;
        };
        draw.measure_text_px = [](void*, vise_str_view_t, float, int32_t, float*, float*) {};
    }
    void frame(double dt = .016) {
        selected.clear();
        labels = rectangles = 0;
        unavailable = false;
        inTick = true;
        tick(user, dt);
        inTick = false;
        if (render) render(user, &draw);
        CHECK(valid);
    }
    void until(auto predicate) {
        for (int n = 0; n < 2000; ++n) {
            frame();
            if (predicate()) return;
            Sleep(2);
        }
        throw std::runtime_error("timed out waiting for the menu or preview");
    }
};

void checkWorldTransporter(int layers) {
    Host host;
    host.layers=layers;
    host.inTick=true;
    host.draw.draw_line=[](void*,float,float,float,float,float,float,float,float,float){};
    workshop::Transporter beam;
    beam.start(&host.api,vise::game::model_hash64("focusrs_gta5"),{10,20,30},0.f);
    beam.update(&host.api,.2f,.2f);
    beam.update(&host.api,.4f,.2f);
    beam.draw(host.draw);
    CHECK(host.requests==layers && host.creates==layers && host.moved==layers);
    CHECK(host.rectangles==0 && host.valid);
    if (layers==5) beam.update(&host.api,3.f,.1f);
    beam.stop(&host.api);
    beam.stop(&host.api);
    CHECK(host.removed==layers && host.releases==layers && host.valid);
}

void checkLightning() {
    Host props;
    props.layers=1;
    props.inTick=true;
    workshop::Lightning effect;
    effect.prepare(&props.api,{10,28,29.5f},0);
    effect.update(&props.api,.1);
    effect.update(&props.api,.2);
    CHECK(props.creates==2 && !props.moved);
    effect.strike(&props.api,{10,28,29},.8);
    CHECK(props.moved==2 && !effect.ready(.85) && effect.ready(.93));
    effect.update(&props.api,1.4);
    effect.stop(&props.api);
    CHECK(props.removed==2 && props.releases==2 && props.valid);
    Host host;
    host.road=true;
    host.highDetail=false;
    host.inTick=true;
    workshop::Spawn spawn;
    CHECK(spawn.request("c8c_gta5",false,workshop::SpawnEffect::Lightning));
    auto advance=[&](double dt) { spawn.tick(&host.api,dt); CHECK(host.valid); };
    advance(.01);
    advance(.01);
    CHECK(host.creates==1);
    host.vehicles=3;
    advance(.1);
    advance(.4);
    CHECK(!host.visible && !host.lights && !spawn.takeSound());
    host.highDetail=true;
    advance(.1);
    advance(.64);
    CHECK(host.lights>0 && !host.visible);
    const auto strike=spawn.takeSound();
    CHECK(strike && strike->effect==workshop::SpawnEffect::Lightning);
    CHECK(strike->origin.x==10 && strike->origin.y==28 && strike->origin.z==29);
    CHECK(!spawn.takeSound());
    advance(.13);
    CHECK(host.alpha==255 && host.visible && host.restoredCars==1);
    const auto lights=host.lights;
    CHECK(!spawn.request("dmc12_gta5",false,workshop::SpawnEffect::Lightning));
    advance(.65);
    advance(1.5);
    CHECK(host.lights==lights && host.releases==1 && !spawn.takeSound());

    // A new vehicle can be submitted after the previous effect is released.
    host.vehicles=1;
    CHECK(spawn.request("dmc12_gta5",false,workshop::SpawnEffect::Lightning));
    advance(.01);
    advance(.01);
    CHECK(host.creates==2 && host.requested==vise::game::model_hash64("dmc12_gta5"));
    host.vehicles=3;
    advance(.1);
    advance(.64);
    advance(.13);
    CHECK(host.visible && host.restoredCars==2 && host.lights>lights);
    CHECK(spawn.takeSound() && !spawn.takeSound());
    advance(2.2);
    CHECK(host.requests==2 && host.releases==2);
}

void checkTransporter() {
    Host host;
    host.road=true;
    host.highDetail=false;
    host.selectedWrap = 0xe8ee747e;
    host.livery = 0x1111; // donor default
    host.draw.draw_line=[](void*,float,float,float,float,float,float,float,float,float){};
    workshop::Spawn spawn;
    auto advance=[&](double dt) {
        host.inTick=true;
        spawn.tick(&host.api,dt);
        host.inTick=false;
        host.rectangles=0;
        spawn.draw(host.draw);
        CHECK(host.valid);
    };
    CHECK(spawn.request("focusrs_gta5",false,workshop::SpawnEffect::Transporter,host.selectedWrap));
    advance(.01);
    advance(.01);
    const auto shimmer=spawn.takeSound();
    CHECK(shimmer && shimmer->effect==workshop::SpawnEffect::Transporter);
    CHECK(shimmer->origin.x==10 && shimmer->origin.y==28 && shimmer->origin.z==29.5f);
    advance(.30);
    CHECK(host.creates==0 && !spawn.takeSound());
    advance(.06);
    CHECK(spawn.submitted() && host.creates==1);
    CHECK(!host.liveryRequests && !host.wrapsAdded);
    host.vehicles=3;
    advance(.1);
    CHECK(!host.visible && host.alpha==0 && host.rectangles>0);
    CHECK(host.wrapsAdded==1 && host.livery==host.selectedWrap && !host.warps);
    CHECK(!host.tracker && host.trackerRemovals==1);
    host.tracker=0x2147f71c; // installed by the streamed kit
    host.livery=0; // the high detail body lost the initial selection
    advance(.6);
    CHECK(!host.tracker && host.trackerRemovals==2);
    CHECK(!host.visible && host.alpha==0 && host.rectangles>0);
    const auto sparkle=host.sparkle;
    advance(.1);
    CHECK(host.alpha==0 && host.rectangles>0 && sparkle!=host.sparkle);
    host.highDetail=true;
    advance(.1);
    advance(.45);
    CHECK(!host.visible && host.alpha==0);
    advance(.2);
    CHECK(host.visible && host.alpha==0);
    CHECK(host.wrapsAdded==2 && host.livery==host.selectedWrap && host.liveryRequests==1);
    host.livery=0x2222; // later customization is not overwritten
    advance(.45);
    CHECK(host.alpha>0 && host.alpha<128 && host.rectangles>0);
    auto partial=host.alpha;
    advance(.5);
    CHECK(host.alpha>partial && host.alpha<255);
    advance(.05);
    CHECK(host.restoredCars==1 && host.alpha==255 && host.rectangles>0);
    CHECK(host.livery==0x2222 && host.wrapsAdded==2 && host.warps==0);
    advance(.7);
    CHECK(host.rectangles==0 && !spawn.takeSound());
    advance(1);
    CHECK(host.releases==1);
}

// A car with separate rear rims, and the mod shop natives behind it.
struct RimHost {
    vise_host_api_v1 api{};
    uint64_t car = 42, driver = 1, model = vise::game::model_hash64("demo_gta5");
    std::map<uint32_t, uint32_t> fitted;
    std::map<uint32_t, uint32_t> known;
    bool stuck{}, valid = true;
    int added{}, removed{};

    static uint32_t part(const char* name) { return vise::game::joaat32(name); }
    void factory() { fitted = {{part("rims"), part("rim_demo")}, {part("rims_rear"), part("rim_demo_rear")}}; }
    bool wears(const char* front, const char* rear) {
        return fitted[part("rims")] == part(front) && fitted[part("rims_rear")] == part(rear);
    }
    RimHost() {
        for (auto name : {"rim_demo", "rim_ws_a", "rim_ws_b"}) {
            known[part(name)] = part("rims");
            known[part((std::string(name) + "_rear").c_str())] = part("rims_rear");
        }
        factory();
        api.size = sizeof(api);
        api.abi_major = VISE_ABI_MAJOR;
        api.abi_minor = VISE_ABI_MINOR;
        api.ctx = this;
        api.query_capability = [](void*, vise_str_view_t, int32_t* present) { *present = 1; return VISE_OK; };
        api.invoke_native = [](void* ctx, uint64_t native, vise_native_ctx_v1* call) {
            return static_cast<RimHost*>(ctx)->invoke(native, *call);
        };
    }
    vise_status_t invoke(uint64_t native, vise_native_ctx_v1& call) {
        using namespace vise::natives;
        call.return_count = 2;
        call.returns[0] = call.returns[1] = 0;
        const auto arg = uint32_t(call.args[2]);
        if (native == PLAYER::PLAYER_PED_ID) call.returns[0] = 1;
        else if (native == PED::IS_PED_IN_ANY_VEHICLE) call.returns[0] = car != 0;
        else if (native == PED::GET_VEHICLE_PED_IS_USING) call.returns[0] = car;
        else if (native == VEHICLE::GET_PED_IN_VEHICLE_SEAT) call.returns[0] = driver;
        else if (native == ENTITY::GET_ENTITY_MODEL) call.returns[0] = model;
        else if (native == ENTITY::DOES_ENTITY_EXIST) call.returns[0] = 1;
        else if (native == VEHICLE::_GET_VEHICLE_MOD_ITEM_SLOT) {
            const auto item = known.find(uint32_t(call.args[0]));
            call.returns[0] = item == known.end() ? 0 : item->second;
        } else if (native == VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE) {
            valid &= call.arg_count == 3;
            call.returns[0] = fitted[arg];
        } else if (native == VEHICLE::_ADD_MOD_ITEM_TO_VEHICLE) {
            valid &= call.arg_count == 4 && call.args[0] == car && !call.args[3] && known.contains(arg);
            ++added;
            if (!stuck || !fitted[known[arg]]) fitted[known[arg]] = arg;
        } else if (native == VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE) {
            valid &= call.arg_count == 3 && fitted[known[arg]] == arg;
            ++removed;
            fitted[known[arg]] = 0;
        } else valid = false;
        return VISE_OK;
    }
};

void checkRims() {
    RimHost host;
    workshop::Rims rims;
    auto advance = [&](double dt) { rims.tick(&host.api, dt); CHECK(host.valid); };
    auto put = [&](size_t choice) { rims.browse(choice); rims.select(); advance(.2); };
    CHECK(rims.empty() && !rims.tick(&host.api, 1));
    const workshop::RimList list{{{"A", "rim_ws_a", "a"}, {"B", "rim_ws_b", "b"}, {"Gone", "rim_ws_c", "c"}},
                                 {{"demo_gta5", {"rim_demo", "rim_demo_rear"}}}, {}};
    rims.load(list);
    CHECK(rims.count() == 4 && rims.picture().empty());
    advance(.2);
    CHECK(rims.status() == "Original rims" && !host.added);

    // Both axles change, and the choice is saved once the game has taken it.
    put(1);
    CHECK(rims.picture() == "a" && rims.status() == "Putting on A" && !rims.takeSave());
    advance(1.6);
    CHECK(rims.status() == "A" && host.wears("rim_ws_a", "rim_ws_a_rear") && host.added == 2);
    CHECK((rims.takeSave() == workshop::RimChoices{{"demo_gta5", "rim_ws_a"}}) && !rims.takeSave());

    // An old rim that blocks the new one comes off first.
    host.stuck = true;
    put(2);
    advance(1.6);
    CHECK(host.removed == 2);
    advance(1.6);
    CHECK(rims.status() == "B" && host.wears("rim_ws_b", "rim_ws_b_rear") && rims.takeSave());
    host.stuck = false;

    // A rim that the game does not know leaves the car and the saved choice alone.
    put(3);
    advance(1.6);
    CHECK(rims.status() == "Not in the game: Gone" && host.wears("rim_ws_b", "rim_ws_b_rear") && !rims.takeSave());

    // The next car of this model gets the saved rims, and a refresh of the menu does not lose them.
    host.car = 43;
    host.factory();
    advance(.2);
    CHECK(rims.status() == "Putting on B" && rims.index() == 2);
    auto worn = list;
    worn.worn = {{"demo_gta5", "rim_ws_b"}};
    rims.load(worn);
    advance(1.6);
    CHECK(rims.status() == "B" && host.wears("rim_ws_b", "rim_ws_b_rear") && !rims.takeSave());

    // Rims from the mod shop stay on when the player gets back in.
    host.factory();
    host.car = 0;
    advance(.2);
    CHECK(rims.status() == "Drive a Workshop car");
    auto added = host.added;
    host.car = 43;
    advance(.2);
    CHECK(host.added == added && host.wears("rim_demo", "rim_demo_rear"));

    put(0);
    advance(1.6);
    CHECK(rims.status() == "Original rims" && rims.takeSave() == workshop::RimChoices{});

    // Passengers and other cars can browse, but nothing happens to the car.
    added = host.added;
    host.driver = 9;
    advance(.2);
    put(1);
    CHECK(rims.status() == "Drive a Workshop car" && rims.index() == 1);
    host.driver = 1;
    host.car = 44;
    host.model = 5;
    advance(.2);
    put(1);
    advance(1.6);
    CHECK(rims.status() == "Not for this car" && host.added == added && !rims.takeSave());
}

int wmain(int argc, wchar_t** argv) try {
    CHECK(argc == 3);
    checkRims();
    checkTransporter();
    checkLightning();
    checkWorldTransporter(2);
    checkWorldTransporter(5);
    static_assert(vise::game::model_hash64("focusrs_gta5") == 0x0b14a13458ee9bf5ULL);
    workshop::SpawnShortcut button;
    CHECK(!button.sample(false, true));
    CHECK(!button.sample(true, true)); // carried into page
    CHECK(!button.sample(true, false));
    CHECK(button.sample(true, true));
    CHECK(!button.sample(true, true)); // held
    CHECK(!button.sample(true, false));
    CHECK(!button.sample(false, true)); // left the gallery
    CHECK(!button.sample(true, true));
    Fixture f;
    auto path = f.root / "plugins/workshop-browser.asi";
    fs::create_directories(path.parent_path());
    fs::copy_file(argv[2], path);
    const auto images = f.root / "previews";
    CHECK(SetEnvironmentVariableW(L"WORKSHOP_BROWSER_PREVIEWS", images.c_str()));
    auto plugin = LoadLibraryW(path.c_str());
    CHECK(plugin);
    auto init = symbol<vise_plugin_entry_fn>(plugin, "vise_plugin_init");
    auto shutdown = symbol<vise_plugin_shutdown_fn>(plugin, "vise_plugin_shutdown");
    Host host;
    vise_plugin_info_v1 info{};
    host.api.size = 8;
    CHECK(init(&host.api, &info) == VISE_ERR_ABI_MISMATCH);
    host.api.size = sizeof(host.api);
    CHECK(init(&host.api, &info) == VISE_OK);
    CHECK(init(&host.api, &info) == VISE_ERR_ALREADY_REGISTERED);
    CHECK(host.tick && host.render);
    host.frame();

    auto fixture = LoadLibraryW(argv[1]);
    CHECK(fixture);
    auto configure = symbol<void (*)(const void*, const char*)>(fixture, "configure");
    static_assert(sizeof(vise_menu_ext_v1) == sizeof(workshop::Menu));
    auto menu = *global_plugin_menu_ext_v1();
    menu.size = offsetof(vise_menu_ext_v1, register_info);
    configure(&menu, here);
    host.frame();
    CHECK(!registry.find_submenu(id));
    menu.size = sizeof(menu);
    auto oldSet = menu.set_int;
    menu.set_int = nullptr;
    host.frame();
    CHECK(!registry.find_submenu(id));
    menu.set_int = oldSet;
    registry.set_menu_open(true);
    host.until([]{ return row("No vehicles installed").handle; });
    CHECK(registry.find_submenu(id)->title == "Vehicle Workshop");
    CHECK(!host.drawn);

    for (int i = 100; i < 166; ++i) {
        auto dir = f.package("fixture_" + std::to_string(i));
        std::ofstream(dir / "rvr-installed.txt") << 1000 - i;
    }
    png(images / "fixture_100.png", red);
    png(images / "fixture_101.png", red);
    png(images / "fixture_164.png", green);
    std::ofstream(images / "fixture_103.png") << "bad";
    action("Refresh vehicles");
    host.until([]{ return selector().handle; });
    CHECK(selector().int_max == 65 && row("Position").info_text == "1 / 66");
    host.until([&]{ return host.drawn > 0; });
    CHECK(host.uploadedRed && host.selected == "fixture_100");
    CHECK(host.labels == 2 && host.rectangles == 2 && row("Close gallery").handle);
    for (int i = 0; i < 20; ++i) host.frame();
    CHECK(host.uploaded == 1 && host.created == 1);
    selectVehicle(1);
    host.until([&]{ return host.uploaded == 2; });
    CHECK(host.created == 1 && host.selected == "fixture_101");

    int before = host.drawn;
    for (int i : {2, 3}) {
        selectVehicle(i);
        host.until([&]{ return host.unavailable; });
        CHECK(host.drawn == before);
    }
    for (int i = 0; i < 300; ++i) selectVehicle(i % 3);
    auto page = row("Page").handle;
    CHECK(registry.set_int(page, 2) == VISE_OK);
    CHECK(registry.notify_int(page, 2));
    CHECK(selector().int_max == 3 && row("Position").info_text == "65 / 66");
    host.until([&]{ return host.drawn > before; });
    CHECK(!host.uploadedRed && host.selected == "fixture_164" && host.created == 2 && host.destroyed == 1);
    selectVehicle(-1);
    CHECK(selector().label == "fixture_165" && selector().int_value == 2);
    selectVehicle(2);
    CHECK(selector().label == "fixture_164" && selector().int_value == 1);
    host.frame();
    CHECK(!host.nativeCalls);

    before = host.drawn;
    action("Close gallery");
    host.frame();
    CHECK(host.selected.empty() && host.drawn == before && host.destroyed == host.created);
    action("Open gallery");
    configure(&menu, away);
    host.frame();
    CHECK(host.drawn == before && host.selected.empty());
    configure(&menu, here);
    host.until([&]{ return host.drawn > before; });
    before = host.drawn;
    configure(&menu, away);
    host.frame();
    CHECK(host.drawn == before && host.selected.empty() && host.created == host.destroyed);
    configure(&menu, nullptr);
    host.frame();
    CHECK(host.drawn == before && row("Preview unavailable").handle);
    configure(&menu, here);
    host.until([&]{ return host.drawn > before; });
    registry.set_menu_open(false);
    host.frame();
    CHECK(host.selected.empty() && host.destroyed == host.created);
    registry.set_menu_open(true);
    host.draw.size = offsetof(vise_draw_api_v1, create_canvas);
    host.frame();
    CHECK(row("Preview unavailable").handle && selector().handle);
    host.draw.size = sizeof(host.draw);
    host.draw.update_canvas = nullptr;
    selectVehicle(1);
    host.frame();
    CHECK(host.selected.empty() && selector().handle);
    action("Refresh vehicles");
    host.until([]{ return selector().handle; });
    CHECK(row("Position").info_text == "66 / 66");
    configure(&menu, away);
    selectVehicle(1);
    host.frame();
    CHECK(!host.nativeCalls);
    configure(&menu, here);
    selectVehicle(1); // VISE Select on the active integer row
    CHECK(!host.nativeCalls);
    host.loaded = false;
    host.frame();
    CHECK(host.requests == 1 && host.requested == vise::game::model_hash64("fixture_165"));
    selectVehicle(0); // queued spawn retains the ID selected at activation
    host.frame();
    CHECK(!host.creates);
    host.loaded = true;
    host.result = 0;
    host.frame();
    CHECK(host.creates == 1 && !host.releases);
    host.result = 1;
    host.frame();
    CHECK(host.creates == 2 && row("Spawn").info_text == "Spawning fixture_165");
    selectVehicle(0);
    host.frame(3.1);
    CHECK(host.releases == 1 && host.requests == 1);
    selectVehicle(0);
    host.frame();
    host.loaded = false;
    host.frame(10.1);
    CHECK(host.releases == 2 && host.creates == 2 && row("Spawn").info_text.starts_with("Timed out"));
    host.loaded = true;
    host.result = -1;
    selectVehicle(0);
    host.frame();
    host.frame();
    CHECK(host.releases == 3 && host.creates == 3 && row("Spawn").info_text.starts_with("Refused"));
#ifdef WORKSHOP_RESPAWN_TRACE
    CHECK(host.log.find("stage=before_request loaded=false repeat=false") != std::string::npos);
    // Back to the first accepted model after another model timed out and was refused.
    selectVehicle(1);
    selectVehicle(1);
    host.log.clear();
    host.loaded = false;
    host.frame();
    host.frame(7);
    CHECK(host.requests == 4 && host.creates == 3 && host.releases == 3);
    CHECK(host.log.find("stage=before_request loaded=false repeat=true") != std::string::npos);
    host.loaded = true;
    host.result = 0;
    const auto start = std::chrono::steady_clock::now();
    host.frame();
    CHECK(row("Spawn").info_text == "Model loaded. Spawning in 10s");
    selectVehicle(1); // Repeated input must not bypass or restart the countdown.
    host.frame(10.1); // A large tick delta cannot expire the hold or the loading timeout.
    CHECK(host.requests == 4 && host.creates == 3 && host.releases == 3);
    CHECK(host.log.find("stage=create_call") == std::string::npos);
    for (int i = 0; i < 600 && host.creates == 3; ++i) {
        Sleep(20);
        host.frame(.02);
    }
    CHECK(std::chrono::steady_clock::now() - start >= std::chrono::seconds(10));
    CHECK(host.creates == 4 && host.releases == 3);
    CHECK(host.log.find("stage=ready") < host.log.find("stage=hold loaded=true"));
    CHECK(host.log.find("stage=hold loaded=true") < host.log.find("stage=hold_complete"));
    CHECK(host.log.find("stage=hold_complete") < host.log.find("stage=create_call"));
    CHECK(host.log.find("stage=create_return result=0") != std::string::npos);
    host.result = 1;
    host.frame();
    CHECK(host.creates == 5 && host.requests == 4);
    host.frame(3.1);
    CHECK(host.releases == 4 && host.log.find("stage=release") != std::string::npos);
    selectVehicle(1);
    host.frame();
    host.frame();
    host.loaded = false;
    host.frame();
    CHECK(row("Spawn").info_text.starts_with("Model unloaded") && host.releases == 5 && host.creates == 5);
    host.loaded = true;
    selectVehicle(1);
    host.frame();
    host.frame();
    ++host.playerGeneration;
    host.frame();
    CHECK(row("Spawn").info_text.starts_with("Player changed") && host.releases == 6 && host.creates == 5);
#endif
    shutdown(&host.api);
    CHECK(!host.tick && !host.render && !registry.find_submenu(id));
    CHECK(!host.pause.on_select && host.attempts==1 && host.valid);

    // Earlier VISE hosts reject the top-level flag. Verify the individual
    // row fallback, command ownership and resume without a spawn request.
    Host legacy;
    legacy.legacy=true;
    legacy.draw.draw_line=[](void*,float,float,float,float,float,float,float,float,float){};
    legacy.draw.draw_canvas=[](void*,uint32_t,float,float,float,float,float,float,float,float){return 1;};
    legacy.draw.update_canvas=[](void*,uint32_t,const uint8_t*,size_t,uint32_t){return 1;};
    legacy.draw.destroy_canvas=[](void*,uint32_t){};
    CHECK(init(&legacy.api,&info)==VISE_OK);
    legacy.frame();
    CHECK(legacy.attempts==2 && legacy.pause.on_select);
    legacy.paused=true;
    CHECK(legacy.pause.on_select(legacy.pause.user,{3,1})==1 && legacy.ownsPage);
    CHECK(legacy.pause.on_command(legacy.pause.user,{3,1},nullptr)==1);
    legacy.frame();
    CHECK(legacy.labels>4 && !legacy.requests);
    legacy.paused=false;
    legacy.frame();
    CHECK(!legacy.ownsPage && legacy.requests==0);
    shutdown(&legacy.api);
    CHECK(!legacy.pause.on_select && legacy.valid);

    host.api.register_hud = nullptr;
    CHECK(init(&host.api, &info) == VISE_OK);
    host.until([]{ return selector().handle; });
    selectVehicle(5);
    CHECK(row("Position").info_text == "6 / 66" && row("Preview unavailable").handle);
    // Even instant outside spawns now take a pre-create handle snapshot.
    const auto beforeEntry = host.sets;
    CHECK(beforeEntry > 0 && beforeEntry == host.destroyedSets && !host.warps && !row("Spawn inside").toggle_state);
    CHECK(registry.invoke_toggle(row("Spawn inside").handle, true));
    action("Refresh vehicles");
    host.until([]{ return selector().handle; });
    CHECK(row("Spawn inside").toggle_state && host.sets == beforeEntry);
    const auto released = host.releases;
    host.result = 1;
    selectVehicle(5);
    CHECK(registry.invoke_toggle(row("Spawn inside").handle, false));
    host.frame();
    host.frame();
    CHECK(host.sets == beforeEntry + 1 && !host.warps);
    host.vehicles = 2; // existing vehicle plus unrelated new vehicle
    host.frame(.2);
    CHECK(!host.warps && !host.hotwires && !host.owned);
    host.vehicles = 3;
    host.frame(.2);
    host.frame(.2);
    CHECK(host.warps == 1 && row("Spawn").info_text.starts_with("Entering "));
    CHECK(host.owned == 1 && host.notStolen == 1 && host.hotwires == 1);
    CHECK(host.unlocks == 1 && host.keys == 1 && host.neverUnlocks == 1);
    CHECK(!host.tracker && host.trackerRemovals == 1);
    host.seated = true;
    host.frame(.2);
    CHECK(row("Spawn").info_text == "Entered fixture_105");
    host.frame(3.1);
    CHECK(host.sets == host.destroyedSets && host.releases == released + 1);
    host.frame(1.2);
    CHECK(host.hotwires == 3 && host.keys == 3 && host.owned == 1);
    CHECK(host.ignitions == 1 && !host.stolen && host.notStolen == 2);
    host.seated = false;
    CHECK(registry.invoke_toggle(row("Spawn inside").handle, true));
    auto beginSpawn = [&](int index) {
        host.vehicles = 1;
        selectVehicle(index);
        selectVehicle(index);
        host.frame();
        host.frame();
        host.vehicles = 3;
    };
    host.occupied = true;
    beginSpawn(6);
    host.frame(.2);
    CHECK(row("Spawn").info_text.starts_with("Seat occupied"));
    host.frame(3.1);
    host.occupied = false;
    beginSpawn(7);
    ++host.playerGeneration;
    host.frame(.2);
    CHECK(row("Spawn").info_text.starts_with("Player changed"));
    host.frame(3.1);
    beginSpawn(8);
    host.vehicles = 4;
    host.frame(.2);
    CHECK(row("Spawn").info_text.starts_with("Multiple matches"));
    host.frame(3.1);
    beginSpawn(9);
    host.frame(3.1);
    CHECK(row("Spawn").info_text.starts_with("Entry timed out"));
    host.lookupFailed = true;
    beginSpawn(10);
    CHECK(row("Spawn").info_text.starts_with("Vehicle lookup unavailable"));
    CHECK(host.warps == 1 && host.sets == host.destroyedSets && host.releases == released + 6);
    CHECK(host.owned == 1 && host.hotwires == 3);
    CHECK(host.grounded==0);
    host.lookupFailed=false;
    host.road=true;
    host.wet=true;
    const int beforeWater=host.creates;
    beginSpawn(11);
    CHECK(host.creates==beforeWater && row("Spawn").info_text.starts_with("No suitable ground"));
    host.wet=false;
    host.steep=true;
    beginSpawn(11);
    CHECK(host.creates==beforeWater);
    host.steep=false;
    host.badBounds=true;
    beginSpawn(11);
    CHECK(host.creates==beforeWater);
    host.badBounds=false;
    beginSpawn(12);
    host.frame(.2);
    CHECK(host.grounded==1 && host.warps==2);
    host.frame(3.1);
    CHECK(registry.invoke_toggle(row("Spawn inside").handle, false));
    host.wetFront=true;
    beginSpawn(13);
    host.frame(.2);
    host.frame(.2);
    CHECK(host.grounded==2 && host.warps==2 && host.valid);
    CHECK(host.liveryRequests == 0);
    host.frame(3.1);
    host.highDetail=false;
    host.livery = 0x4ae8bda5;
    host.wetFront=false;
    beginSpawn(14);
    host.frame(.1);
    host.frame(.2);
    CHECK(host.hiddenCars==1 && !host.restoredCars);
    host.highDetail=true;
    host.frame(.2);
    CHECK(!host.visible && host.restoredCars==0);
    CHECK(host.liveryRequests == 0);
    host.frame(.65);
    CHECK(host.valid && host.liveryRequests == 1);
    host.livery = 0;
    CHECK(host.visible && host.restoredCars==1);
    host.frame(3.1);
    host.highDetail=false;
    beginSpawn(15);
    host.frame(.2);
    host.frame(1.1);
    CHECK(!host.visible);
    host.frame(.8);
    CHECK(host.visible && host.hiddenCars==2 && host.restoredCars==2 && host.valid);
    host.frame(3.1);
    // Losing the player partway through streaming must unhide the vehicle.
    beginSpawn(16);
    host.frame(.1);
    CHECK(!host.visible && host.alpha==0);
    ++host.playerGeneration;
    host.frame(.1);
    CHECK(host.visible && host.alpha==255 && host.restoredCars==3);
    CHECK(host.sets==host.destroyedSets);

    // The rims rows only appear once Workshop has installed some. Browsing wraps like the vehicle row.
    CHECK(!row("Rims").handle);
    const auto list = f.root / "mods/stream/workshop-rims/rvr-rims-menu.json";
    fs::create_directories(list.parent_path());
    std::ofstream(list) << R"({"rims":[{"name":"First","part":"rim_ws_a","id":"a"},{"name":"Last","part":"rim_ws_b","id":"b"}],"cars":{}})";
    action("Refresh vehicles");
    host.until([]{ return row("Rims").handle; });
    CHECK(row("Rims").info_text == "Drive a Workshop car");
    auto browse = [&](const char* from, int value, const char* to) {
        const auto h = row(from).handle;
        CHECK(registry.set_int(h, value) == VISE_OK && registry.notify_int(h, value));
        CHECK(row(to).handle == h);
    };
    CHECK(row("Original rims").int_max == 4 && row("Original rims").int_value == 1);
    browse("Original rims", 0, "Last");
    CHECK(row("Last").int_value == 3);
    browse("Last", 4, "Original rims");
    browse("Original rims", 2, "First");
    browse("First", 2, "First");
    for (int i = 0; i < 20; ++i) host.frame();
    CHECK(row("Rims").info_text == "Drive a Workshop car" && selector().handle);
    shutdown(&host.api);
    CHECK(!registry.find_submenu(id));
    FreeLibrary(plugin);
    FreeLibrary(fixture);
    std::cout << "ASI lifecycle, registry, navigation and HUD checks passed\n";
    return 0;
} catch (const std::exception& e) {
    std::cerr << e.what() << "\n";
    return 1;
}
