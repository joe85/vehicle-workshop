#include "effect_prop.hpp"

namespace workshop {
using namespace vise::natives;
using vise::game::NativeInvoker;
namespace {
constexpr uint64_t createObject=0x5649534543524F31ull;
vise::NativeHandle find(const NativeInvoker& game,uint64_t model,vise::Vec3 where) {
    for (bool mission : {true,false}) {
        auto h=game.call<vise::NativeHandle>(OBJECT::GET_CLOSEST_OBJECT_OF_TYPE,where,2.5f,model,uint64_t{},mission);
        if (h.valid() && game.call<bool>(ENTITY::DOES_ENTITY_EXIST,h)
            && game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL,h)==model) return h;
    }
    return {};
}
}

bool EffectProp::resolve(const NativeInvoker& game,vise::Vec3 stage,float heading) {
    if (!model) return false;
    if (!submitted) {
        if (game.call<bool>(STREAMING::HAS_MODEL_LOADED,model) && !find(game,model,stage).valid())
            submitted=game.call<int32_t>(createObject,model,stage,false)==1;
        return false;
    }
    if (!object.valid()) {
        object=find(game,model,stage);
        if (!object.valid()) return false;
        game.invoke_void(ENTITY::SET_ENTITY_COLLISION,object,false,false,false);
        game.invoke_void(ENTITY::FREEZE_ENTITY_POSITION,object,true);
        game.invoke_void(ENTITY::SET_ENTITY_HEADING,object,heading);
    }
    return game.call<bool>(ENTITY::DOES_ENTITY_EXIST,object) &&
           game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL,object)==model;
}

bool EffectProp::release(const NativeInvoker& game,vise::Vec3 stage) {
    if (!model) return false;
    if (submitted && !object.valid()) object=find(game,model,stage);
    const bool exists=object.valid() && game.call<bool>(ENTITY::DOES_ENTITY_EXIST,object)
        && game.call<uint64_t>(ENTITY::GET_ENTITY_MODEL,object)==model;
    if (exists) {
        alignas(16) auto handle=object;
        game.invoke_void(ENTITY::SET_ENTITY_VISIBLE,handle,false);
        game.invoke_void(OBJECT::DELETE_OBJECT,&handle);
    }
    game.invoke_void(STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED,model);
    *this={};
    return exists;
}
}
