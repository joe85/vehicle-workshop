-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

local JUMP_IMPULSE_MPS = 5.0
local JUMP_COOLDOWN_S = 0.6
local KEY, PAD = "LCTRL", "L3"
local FRONT_KEY, REAR_KEY, STICK = "PAGEUP", "PAGEDOWN", "LY"
local cooldown = 0
local HOLD_PITCH, HOLD_ROLL = 0.22, 0.22
local HOLD_FORCE = 4000
local hold_mode = 0
local RAISE_PHASE, LOWER_PHASE = 0.25, 0.75
local lastPlay, playFailed, clipMissing = 0, false, false
local poseCar, poseDict, poseTarget, posing = nil, nil, nil, false
local plugin_ready, plugin_active = false, false
vise.log("hydraulics: rotation hold default")
vise.events.on("workshop:hydraulics:ready", function() plugin_ready = true end)
local CLIP = vise.joaat("hydraulics")

local function driverCar()
    local ped = call("PLAYER::GET_PLAYER_PED", "i32->h", 0)
    if not vise.native.handle_valid(ped)
        or not call("PED::IS_PED_IN_ANY_VEHICLE", "h,b->b", ped, false) then
        return
    end
    local car = call("PED::GET_VEHICLE_PED_IS_USING", "h,b->h", ped, false)
    if not vise.native.handle_valid(car)
        or call("VEHICLE::GET_PED_IN_VEHICLE_SEAT", "h,i32->h", car, -1) ~= ped then
        return
    end
    local supported = models[call("ENTITY::GET_ENTITY_MODEL", "h->u64", car)]
    if supported then return car, supported end
end

local function jump(car, forced)
    local ok, on_wheels = pcall(call, "VEHICLE::IS_VEHICLE_ON_ALL_WHEELS", "h->b", car)
    if not ok or not on_wheels then return end
    local ok_v, vx, vy, vz = pcall(call, "ENTITY::GET_ENTITY_SPEED_VECTOR", "h,b->v3", car, false)
    if not ok_v then return end
    local stick_x = vise.input.pad_axis("LX")
    local stick_y = vise.input.pad_axis(STICK)
    local pitch_delta, roll_delta = 0, 0
    if forced == 1 or vise.input.is_down(FRONT_KEY) or stick_y > 0.3 then
        pitch_delta = 0.22
    end
    if forced == -1 or vise.input.is_down(REAR_KEY) or stick_y < -0.3 then
        pitch_delta = -0.22
    end
    if stick_x > 0.3 then roll_delta = 0.22 end
    if stick_x < -0.3 then roll_delta = -0.22 end
    if pitch_delta ~= 0 or roll_delta ~= 0 then
        local ok_r, pitch, roll, yaw = pcall(
            call, "ENTITY::GET_ENTITY_ROTATION", "h,i32->v3", car, 2
        )
        if ok_r then
            pcall(
                call,
                "ENTITY::SET_ENTITY_ROTATION",
                "h,v3,i32,b->",
                car,
                pitch + pitch_delta,
                roll + roll_delta,
                yaw,
                2,
                true
            )
        end
    end
    local vz_next = math.min(math.max(vz + JUMP_IMPULSE_MPS, JUMP_IMPULSE_MPS), 6.0)
    local ok_jump = pcall(
        call,
        "ENTITY::SET_ENTITY_VELOCITY",
        "h,v3->",
        car,
        vx,
        vy,
        vz_next
    )
    if not ok_jump then return end
    cooldown = JUMP_COOLDOWN_S
    vise.log("hydraulics: jump")
end

local function attitudeTarget()
    local stick_x = vise.input.pad_axis("LX")
    local stick_y = vise.input.pad_axis(STICK)
    local pitch, roll = 0, 0
    if vise.input.is_down(FRONT_KEY) or stick_y > 0.3 then pitch = HOLD_PITCH end
    if vise.input.is_down(REAR_KEY) or stick_y < -0.3 then pitch = -HOLD_PITCH end
    if stick_x > 0.3 then roll = HOLD_ROLL end
    if stick_x < -0.3 then roll = -HOLD_ROLL end
    return pitch, roll
end

local function emitHold(active, mode, pitch, roll)
    if not plugin_ready then return end
    if not active then
        if plugin_active then
            plugin_active = false
            vise.events.emit("workshop:hydraulics", { active = false })
        end
        return
    end
    plugin_active = true
    vise.events.emit("workshop:hydraulics", {
        active = true,
        mode = mode == 1 and "force" or "rotation",
        pitch = pitch,
        roll = roll,
    })
end

local function holdAttitude(car, dt)
    local pitch_target, roll_target = attitudeTarget()
    if pitch_target == 0 and roll_target == 0 then return end
    local ok, pitch, roll, yaw = pcall(
        call, "ENTITY::GET_ENTITY_ROTATION", "h,i32->v3", car, 2
    )
    if not ok then return end
    local blend = math.min(1, dt * 12)
    pcall(
        call,
        "ENTITY::SET_ENTITY_ROTATION",
        "h,v3,i32,b->",
        car,
        pitch + (pitch_target - pitch) * blend,
        roll + (roll_target - roll) * blend,
        yaw,
        2,
        true
    )
end

local function holdForce(car)
    local stick_x = vise.input.pad_axis("LX")
    local stick_y = vise.input.pad_axis(STICK)
    local pitch_dir, roll_dir = 0, 0
    if vise.input.is_down(FRONT_KEY) or stick_y > 0.3 then pitch_dir = 1 end
    if vise.input.is_down(REAR_KEY) or stick_y < -0.3 then pitch_dir = -1 end
    if stick_x > 0.3 then roll_dir = 1 end
    if stick_x < -0.3 then roll_dir = -1 end
    local function push(off_x, off_y, dir)
        pcall(
            call,
            "ENTITY::APPLY_FORCE_TO_ENTITY",
            "h,i32,v3,v3,i32,b,b,b,b,b->",
            car,
            0,
            0,
            0,
            HOLD_FORCE * dir,
            off_x,
            off_y,
            0,
            -1,
            true,
            true,
            true,
            false,
            false
        )
    end
    if pitch_dir ~= 0 then
        push(0, 1.5, pitch_dir)
        push(0, -1.5, -pitch_dir)
    end
    if roll_dir ~= 0 then
        push(0.9, 0, roll_dir)
        push(-0.9, 0, -roll_dir)
    end
end

local function animParams(dict, phase)
    local buf = buffer.create(0x90)
    buffer.writeu32(buf, 0x08, dict)
    buffer.writeu32(buf, 0x0C, CLIP)
    buffer.writef32(buf, 0x10, phase)
    buffer.writef32(buf, 0x14, 0)
    buffer.writef32(buf, 0x18, 1)
    buffer.writef32(buf, 0x20, 0.1)
    buffer.writef32(buf, 0x24, 0.1)
    buffer.writei32(buf, 0x28, -1)
    buffer.writef32(buf, 0x50, -1)
    return buf
end

local function stopPose()
    if poseCar and posing then
        pcall(call, "ENTITY::STOP_ENTITY_ANIM", "h,u32,u32,f32->", poseCar, poseDict, CLIP, 0.15)
    end
    poseCar, poseDict, poseTarget, posing = nil, nil, nil, false
end

vise.events.on("workshop:hydraulics:set_mode", function(data)
    local mode = data and data.mode
    hold_mode = mode == "force" and 1 or mode == "clip" and 2 or 0
    stopPose()
    vise.log("hydraulics: mode set " .. tostring(mode))
    local names = { "rotation", "force", "clip" }
    pcall(vise.gameui.notice, "toast", "Hydraulics", "Mode: " .. names[hold_mode + 1], nil, 2)
end)

local function poseHold(car, dict, dt)
    local stick = vise.input.pad_axis(STICK)
    local target = 1
    if vise.input.is_down(REAR_KEY) or stick < -0.3 then target = -1 end
    if target == poseTarget then return end
    if lastPlay > 0 then return end
    pcall(call, "STREAMING::REQUEST_ANIM_DICT", "u32->", dict)
    local ok, loaded = pcall(call, "STREAMING::HAS_ANIM_DICT_LOADED", "u32->b", dict)
    if not ok or not loaded then
        if not clipMissing then
            clipMissing = true
            vise.log("hydraulics: clip unavailable")
        end
        return
    end
    clipMissing = false
    local phase = target > 0 and RAISE_PHASE or LOWER_PHASE
    local ok_play = pcall(call, "TASK::PLAY_ENTITY_SCRIPTED_ANIM", "h,buf->", car, animParams(dict, phase))
    if ok_play then
        poseCar, poseDict, poseTarget, posing = car, dict, target, true
        lastPlay = 0.15
        playFailed = false
        vise.log("hydraulics: clip playing")
    elseif not playFailed then
        playFailed = true
        vise.log("hydraulics: playback failed")
    end
end

vise.on_tick(function(dt)
    cooldown = math.max(0, cooldown - dt)
    lastPlay = math.max(0, lastPlay - dt)
    if not vise.native.available() then return end
    local car, dict = driverCar()
    if not car then
        stopPose()
        return
    end
    if car ~= poseCar then stopPose() end
    local front = vise.input.just_pressed(FRONT_KEY)
    local rear = vise.input.just_pressed(REAR_KEY)
    if cooldown <= 0 and (front or rear) then
        jump(car, front and 1 or -1)
        return
    end
    local pressed = vise.input.just_pressed(KEY) or vise.input.pad_just_pressed(PAD)
    if pressed and cooldown <= 0 then jump(car) end
    if vise.input.pad_just_pressed("R3") then
        hold_mode = (hold_mode + 1) % 3
        stopPose()
        local names = { "rotation", "force", "clip" }
        vise.log("hydraulics: mode " .. names[hold_mode + 1])
        pcall(vise.gameui.notice, "toast", "Hydraulics",
            "Mode: " .. names[hold_mode + 1], nil, 2)
    end
    local held = vise.input.is_down(KEY) or vise.input.pad_is_down(PAD)
    if held then
        if hold_mode == 2 then
            poseHold(car, dict, dt)
        else
            local pitch, roll = attitudeTarget()
            if plugin_ready then
                emitHold(true, hold_mode, pitch, roll)
            elseif hold_mode == 1 then
                holdForce(car)
            else
                holdAttitude(car, dt)
            end
        end
    else
        if posing then stopPose() end
        emitHold(false)
    end
end)
