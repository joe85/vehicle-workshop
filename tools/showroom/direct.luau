-- Only for the private runner with the reduced Story000 registration callback.
-- Keep the origin player frozen until the room has collision. This runner
-- stays in camera mode and never needs a saved character or a follow camera.
local call = vise.native.call
local x, y, z = -6414, 4122, 36
local phase, elapsed, hits = "wait", 0, 0
local actor, camera
local floorZ, normal = buffer.create(4), buffer.create(16)
local function log(message)
    vise.log("[direct] " .. message)
end

local function focus()
    call("STREAMING::SET_FOCUS_POS_AND_VEL", "v3,v3->", x,y,z,0,0,0)
    call("STREAMING::REQUEST_COLLISION_AT_COORD", "v3->", x,y,z)
end

local function step(dt)
    elapsed += math.clamp(dt, 0.001, 0.25)
    if elapsed > 40 then error("timeout during " .. phase) end
    if phase == "wait" then
        if call("SCRIPT::GET_HASH_OF_THIS_SCRIPT_NAME", "->i32") ~= vise.joaat("story000") then return end
        if call("PLAYER::_IS_PLAYER_SPAWNED", "->b") then error("session already spawned") end
        if elapsed < 1 or not call("DLC::GET_IS_INITIAL_LOADING_SCREEN_ACTIVE", "->b") then return end
        local ped = call("PLAYER::GET_PLAYER_PED", "i32->h", 0)
        if not vise.native.handle_valid(ped) or not call("STREAMING::IS_MODEL_VALID", "u64->b", vise.mm3_64("vw_bay01")) then return end
        local px,py,pz = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3", ped,true)
        if math.abs(px)>1 or math.abs(py)>1 or math.abs(pz-1)>2 then error("unexpected player position") end
        actor = ped
        focus()
        assert(call("STREAMING::LOAD_SCENE_START_SPHERE", "v3,f32,i32->b", x,y,z,55,0), "scene request failed")
        phase, elapsed = "stream", 0
        log("streaming before spawn")
        return
    end
    if actor ~= call("PLAYER::GET_PLAYER_PED", "i32->h", 0) then error("player changed") end
    if phase == "stream" then
        focus()
        if not call("STREAMING::IS_LOAD_SCENE_LOADED", "->b") then return end
        if call("PLAYER::_IS_PLAYER_SPAWNED", "->b") then error("another script spawned the player") end
        call("STREAMING::LOAD_SCENE_STOP", "->")
        call("STREAMING::SET_STREAMING", "b->", true)
        call("STREAMING::SET_ALL_MAPDATA_CULLED", "b->", false)
        camera = call("CAMERA::CREATE_CAMERA_WITH_PARAMS", "u32,v3,v3,f32,b,i32->i32",
            vise.joaat("DEFAULT_SCRIPTED_CAMERA"), x,y-8,z+2, math.rad(-3),0,0,57,true,2)
        assert(camera and camera > 0, "camera creation failed")
        call("CAMERA::SET_CAM_ACTIVE", "i32,b->", camera,true)
        call("CAMERA::RENDER_SCRIPT_CAMS", "b,b,i32,b,b,i32->", true,false,0,true,false,0)
        call("ENTITY::FREEZE_ENTITY_POSITION", "h,b->", actor,true)
        call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET", "h,v3,b,b,b,f32->", actor,x,y,z+1.1,false,false,false,0)
        call("ENTITY::SET_ENTITY_HEADING", "h,f32->", actor,0)
        call("SCRIPT::_SIGNAL_PLAYER_SPAWNED", "->")
        phase, elapsed = "floor", 0
        log("initial spawn at Bay 01")
        return
    end
    if phase == "floor" then
        focus()
        local ok = call("MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD", "v3,buf,buf->b", x,y,z+3,floorZ,normal)
        hits = ok and math.abs(buffer.readf32(floorZ,0)-z)<0.05 and hits+1 or 0
        if hits < 5 then return end
        call("SCRIPT::SET_NO_LOADING_SCREEN", "b->", true)
        call("SCRIPT::SHUTDOWN_LOADING_SCREEN", "->")
        phase, elapsed = "render", 0
        log("floor verified")
        return
    end
    if not call("CAMERA::IS_CAM_RENDERING", "i32->b", camera)
        or call("DLC::GET_IS_LOADING_SCREEN_ACTIVE", "->b")
        or call("DLC::GET_IS_INITIAL_LOADING_SCREEN_ACTIVE", "->b")
        or call("CAMERA::IS_SCREEN_FADED_OUT", "->b") then return end
    phase = "done"
    log(string.format("ready, ground %.3f, camera %d", buffer.readf32(floorZ,0), camera))
end

vise.on_tick(function(dt)
    if phase == "done" then return end
    local ok, err = pcall(step, dt)
    if not ok then
        if phase == "stream" then pcall(call, "STREAMING::LOAD_SCENE_STOP", "->") end
        phase = "done"
        log("stopped, " .. tostring(err))
    end
end)
