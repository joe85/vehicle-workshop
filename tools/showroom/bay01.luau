-- One-shot entry for the isolated runner. The map owns the geometry.
local call = vise.native.call
local x, y, z = -6414, 4122, 36
local phase, elapsed, hits = "wait", 0, 0
local floorZ, normal = buffer.create(4), buffer.create(16)
local actor = nil

-- Keep this camera for the rest of this dedicated test session. The standard
-- follow camera can cull the room when the player is inside the drawable.
local function studioCamera()
    local camera = call("CAMERA::CREATE_CAMERA_WITH_PARAMS", "u32,v3,v3,f32,b,i32->i32",
        vise.joaat("DEFAULT_SCRIPTED_CAMERA"), x,y-8,z+2, math.rad(-3),0,0,57,true,2)
    assert(camera ~= 0, "camera creation failed")
    call("CAMERA::SET_CAM_ACTIVE", "i32,b->", camera,true)
    call("CAMERA::RENDER_SCRIPT_CAMS", "b,b,i32,b,b,i32->", true,false,0,true,false,0)
end

local function clearFocus()
    if phase == "stream" then
        pcall(call, "STREAMING::CLEAR_FOCUS", "->")
    end
end

local function stop(message)
    clearFocus()
    phase = "done"
    vise.log("[bay01] " .. message)
end

local function step(dt)
    elapsed += math.clamp(dt, 0.001, 0.25)
    local ped = call("PLAYER::GET_PLAYER_PED", "i32->h", 0)
    if phase == "wait" then
        if elapsed > 90 then return stop("player or archetype unavailable") end
        if elapsed < 20 or not vise.native.handle_valid(ped) then return end
        if not call("STREAMING::IS_MODEL_VALID", "u64->b", vise.mm3_64("vw_bay01")) then return end
        actor, phase, elapsed = ped, "stream", 0
        call("STREAMING::SET_FOCUS_POS_AND_VEL", "v3,v3->", x,y,z, 0,0,0)
        vise.log("[bay01] streaming")
    elseif ped ~= actor then
        return stop("player changed")
    elseif phase == "stream" then
        if elapsed > 35 then return stop("no floor at z=36, entry cancelled") end
        call("STREAMING::SET_FOCUS_POS_AND_VEL", "v3,v3->", x,y,z, 0,0,0)
        call("STREAMING::REQUEST_COLLISION_AT_COORD", "v3->", x,y,z)
        local ok = call("MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD", "v3,buf,buf->b", x,y,z+3, floorZ,normal)
        if ok and math.abs(buffer.readf32(floorZ,0)-z) < 0.05 then
            hits += 1
        else
            hits = 0
        end
        if hits < 5 or elapsed < 2 then return end
        call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET", "h,v3,b,b,b,f32->", ped, x,y,z+1.1, false,false,false,0)
        call("ENTITY::SET_ENTITY_HEADING", "h,f32->", ped, 0)
        clearFocus()
        phase, elapsed = "settle", 0
    elseif elapsed >= 4 then
        local px,py,pz = call("ENTITY::GET_ENTITY_COORDS", "h,b->v3",ped,true)
        local accepted = math.abs(px-x)<3 and math.abs(py-y)<3 and pz>=z-0.1 and pz<z+1.5
        if accepted then studioCamera() end
        stop(string.format("%s at %.3f %.3f %.3f, ground %.3f", accepted and "arrived" or "check position", px,py,pz,buffer.readf32(floorZ,0)))
    end
end

vise.on_tick(function(dt)
    if phase == "done" then return end
    local ok, err = pcall(step,dt)
    if not ok then stop(tostring(err)) end
end)
