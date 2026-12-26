-- Session-side code for a future dedicated RAGE program named vw_bay_boot.
-- Requires a resource-bearing script tick. Never starts or moves a player.
local function install(host)
    local call = host.native.call
    local expected = host.joaat("vw_bay_boot")
    local story = host.joaat("story000")
    local model = host.mm3_64("vw_bay01")
    local x, y, z = -6414, 4122, 36
    local height, normal = buffer.create(4), buffer.create(16)
    local phase, elapsed, hits = "waiting", 0, 0
    local focused, rendering, camera = false, false, nil

    local function release()
        if rendering then
            pcall(call, "CAMERA::RENDER_SCRIPT_CAMS", "b,b,i32,b,b,i32->", false,false,0,true,false,0)
            rendering = false
        end
        if camera then
            pcall(call, "CAMERA::DESTROY_CAM", "i32,b->", camera, false)
            camera = nil
        end
        if focused then
            pcall(call, "STREAMING::CLEAR_FOCUS", "->")
            focused = false
        end
    end

    local function stop(reason)
        phase = "stopped"
        release()
        host.log("[showroom] stopped, " .. reason)
    end

    local function step(dt)
        elapsed += math.clamp(dt, 0.001, 0.25)
        local current = call("SCRIPT::GET_HASH_OF_THIS_SCRIPT_NAME", "->i32")
        if bit32.band(current, 0xFFFFFFFF) ~= expected then
            return stop("requires vw_bay_boot")
        end
        if call("SCRIPT::HAS_SCRIPT_WITH_NAME_HASH_LOADED", "u32->b", story) then
            return stop("Story000 loaded")
        end
        if phase == "waiting" then
            if elapsed > 30 then return stop("room archetype unavailable") end
            if not call("STREAMING::IS_MODEL_VALID", "u64->b", model) then return end
            phase, elapsed = "streaming", 0
        end
        if phase == "streaming" then
            if elapsed > 35 then return stop("no stable floor at z=36") end
            focused = true
            call("STREAMING::SET_FOCUS_POS_AND_VEL", "v3,v3->", x,y,z, 0,0,0)
            call("STREAMING::REQUEST_COLLISION_AT_COORD", "v3->", x,y,z)
            local ok = call("MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD", "v3,buf,buf->b",
                x,y,z+3, height,normal)
            hits = ok and math.abs(buffer.readf32(height,0)-z) < 0.05 and hits+1 or 0
            if hits < 5 then return end
            local handle = call("CAMERA::CREATE_CAMERA_WITH_PARAMS", "u32,v3,v3,f32,b,i32->i32",
                host.joaat("DEFAULT_SCRIPTED_CAMERA"), x,y-8,z+2, math.rad(-3),0,0,57,true,2)
            if not handle or handle == 0 or handle == -1 then return stop("camera creation failed") end
            camera = handle
            call("CAMERA::SET_CAM_ACTIVE", "i32,b->", camera,true)
            rendering = true
            call("CAMERA::RENDER_SCRIPT_CAMS", "b,b,i32,b,b,i32->", true,false,0,true,false,0)
            phase, elapsed = "camera", 0
            return
        end
        if not call("CAMERA::IS_CAM_RENDERING", "i32->b", camera) then
            if phase == "ready" or elapsed > 5 then return stop("camera is not rendering") end
        elseif phase == "camera" then
            phase = "ready"
            host.log("[showroom] floor verified and camera rendering")
        end
    end

    host.on_tick(function(dt)
        if phase == "stopped" then return end
        local ok, err = pcall(step, dt)
        if not ok then stop(tostring(err)) end
    end)
    host.on_unload(function(reason)
        phase = "stopped"
        if reason ~= "shutdown" then release() end
    end)
end

if vise then install(vise) end
return install
