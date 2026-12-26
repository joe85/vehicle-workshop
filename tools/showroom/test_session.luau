-- Offline contract tests. Run with the Luau CLI, never in the VISE scripts folder.
local install = require("./showroom_session")
local ids = {vw_bay_boot=0x184A7115, story000=0x5B5EEFFE, DEFAULT_SCRIPTED_CAMERA=3}

local function session()
    local s = {current=ids.vw_bay_boot, story=false, valid=true, floor=36,
        handle=42, rendering=true, calls={}, logs={}}
    local function native(name, signature, ...)
        local args = {...}
        s.calls[name] = (s.calls[name] or 0) + 1
        if name == "SCRIPT::GET_HASH_OF_THIS_SCRIPT_NAME" then return s.current end
        if name == "SCRIPT::HAS_SCRIPT_WITH_NAME_HASH_LOADED" then
            assert(args[1] == ids.story000)
            return s.story
        end
        if name == "STREAMING::IS_MODEL_VALID" then return s.valid end
        if name == "STREAMING::SET_FOCUS_POS_AND_VEL" or name == "STREAMING::REQUEST_COLLISION_AT_COORD" then
            assert(args[1] == -6414 and args[2] == 4122 and args[3] == 36)
            return
        end
        if name == "MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD" then
            if s.fault then error("collision error") end
            buffer.writef32(args[4],0,s.floor)
            return true
        end
        if name == "CAMERA::CREATE_CAMERA_WITH_PARAMS" then
            assert(args[2] == -6414 and args[3] == 4114 and args[4] == 38)
            return s.handle
        end
        if name == "CAMERA::SET_CAM_ACTIVE" or name == "STREAMING::CLEAR_FOCUS" then return end
        if name == "CAMERA::IS_CAM_RENDERING" then return s.rendering end
        if name == "CAMERA::RENDER_SCRIPT_CAMS" then s.enabled = args[1] return end
        if name == "CAMERA::DESTROY_CAM" then s.destroyed = args[1] return end
        error("unexpected native " .. name)
    end
    install({
        native={call=native}, joaat=function(name) return assert(ids[name]) end,
        mm3_64=function(name) assert(name == "vw_bay01") return "0xF682DB4BC71F843B" end,
        log=function(message) table.insert(s.logs,message) end,
        on_tick=function(fn) s.tick=fn end, on_unload=function(fn) s.unload=fn end,
    })
    function s:advance(n)
        for _=1,n do self.tick(0.25) end
        return self.logs[#self.logs] or ""
    end
    return s
end

local wrong = session()
wrong.current = ids.story000
assert(wrong:advance(8):find("requires vw_bay_boot") and not wrong.calls["STREAMING::IS_MODEL_VALID"])
local story = session()
story.story = true
assert(story:advance(8):find("Story000 loaded") and not story.calls["STREAMING::IS_MODEL_VALID"])
local absent = session()
absent.valid = false
assert(absent:advance(125):find("archetype unavailable") and not absent.enabled)
local ground = session()
ground.floor = 35
assert(ground:advance(150):find("no stable floor") and ground.calls["STREAMING::CLEAR_FOCUS"] == 1)
local fault = session()
fault.fault = true
assert(fault:advance(5):find("collision error") and fault.calls["STREAMING::CLEAR_FOCUS"] == 1)
local failed = session()
failed.handle = 0
assert(failed:advance(6):find("creation failed") and not failed.enabled)
local pending = session()
pending.rendering = false
assert(pending:advance(30):find("not rendering") and pending.destroyed == 42 and not pending.enabled)
local ok = session()
ok:advance(4)
ok.floor = 34
ok:advance(1)
ok.floor = 36
assert(ok:advance(4) == "" and not ok.enabled)
assert(ok:advance(1) == "" and ok.enabled)
assert(ok:advance(10):find("camera rendering") and ok.calls["CAMERA::CREATE_CAMERA_WITH_PARAMS"] == 1)
ok.story = true
assert(ok:advance(1):find("Story000 loaded") and not ok.enabled and ok.destroyed == 42)
ok.unload("removed")
assert(ok.calls["STREAMING::CLEAR_FOCUS"] == 1 and ok.calls["CAMERA::DESTROY_CAM"] == 1)
local reload = session()
reload:advance(6)
reload.unload("reload")
assert(reload.destroyed == 42 and not reload.enabled)
print("Showroom session offline checks passed")
