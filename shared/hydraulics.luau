-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

local JUMP_IMPULSE_MPS = 5.0
local JUMP_COOLDOWN_S = 0.6
local HOLD_S = 0.18
local KEY, PAD = "LCTRL", "L3"
local FRONT_KEY, REAR_KEY, STICK = "PAGEUP", "PAGEDOWN", "LY"
local CLIP = vise.joaat("hydraulics")
local RAISE_PHASE, LOWER_PHASE = 0.25, 0.75
local cooldown, lastPlay = 0, 0
local playFailed, clipMissing = false, false
local activeCar, activeDict, posing, poseTarget = nil, nil, false, nil
local pending, holdTime, suspension = false, 0, false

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
    local dict = models[call("ENTITY::GET_ENTITY_MODEL", "h->u64", car)]
    if dict then return car, dict end
end

local function params(dict, phase, rate)
    local buf = buffer.create(0x90)
    buffer.writeu32(buf, 0x08, dict)
    buffer.writeu32(buf, 0x0C, CLIP)
    buffer.writef32(buf, 0x10, phase)
    buffer.writef32(buf, 0x14, rate)
    buffer.writef32(buf, 0x18, 1)
    buffer.writef32(buf, 0x20, 0.1)
    buffer.writef32(buf, 0x24, 0.1)
    buffer.writei32(buf, 0x28, -1)
    buffer.writef32(buf, 0x50, -1)
    return buf
end

local function stop()
    if activeCar and posing then
        pcall(call, "ENTITY::STOP_ENTITY_ANIM", "h,u32,u32,f32->", activeCar, activeDict, CLIP, 0.15)
    end
    posing, poseTarget = false, nil
end

local function jump(car)
    local ok, on_wheels = pcall(call, "VEHICLE::IS_VEHICLE_ON_ALL_WHEELS", "h->b", car)
    if not ok or not on_wheels then return end
    local ok_v, vx, vy, vz = pcall(call, "ENTITY::GET_ENTITY_SPEED_VECTOR", "h,b->v3", car, false)
    if not ok_v then return end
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
    local direction = 0
    local stick = vise.input.pad_axis(STICK)
    if vise.input.is_down(FRONT_KEY) or stick > 0.4 then
        direction = 1
    elseif vise.input.is_down(REAR_KEY) or stick < -0.4 then
        direction = -1
    end
    if direction ~= 0 then
        local heading = call("ENTITY::GET_ENTITY_HEADING", "h->f32", car)
        local rx, ry = math.cos(heading), -math.sin(heading)
        pcall(
            call,
            "ENTITY::SET_ENTITY_ANGULAR_VELOCITY",
            "h,v3->",
            car,
            rx * direction * 0.8,
            ry * direction * 0.8,
            0
        )
    end
    vise.log("hydraulics: jump")
end

local function pose(car, dict, target)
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
    local ok_play = pcall(call, "TASK::PLAY_ENTITY_SCRIPTED_ANIM", "h,buf->", car, params(dict, phase, 0))
    if ok_play then
        posing, poseTarget = true, target
        lastPlay = 0.15
        playFailed = false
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
        stop()
        pending, holdTime, suspension = false, 0, false
        return
    end
    if car ~= activeCar then
        stop()
        activeCar, activeDict = car, dict
    end

    local pressed = vise.input.just_pressed(KEY) or vise.input.pad_just_pressed(PAD)
    local held = vise.input.is_down(KEY) or vise.input.pad_is_down(PAD)
    if pressed then
        pending, holdTime, suspension = true, 0, false
    end
    if pending then
        if held then
            holdTime = holdTime + dt
            if holdTime > HOLD_S then
                suspension, pending = true, false
            end
        else
            if holdTime <= HOLD_S and cooldown <= 0 then
                jump(car)
            end
            pending = false
        end
    end
    if not held then
        if suspension or posing then stop() end
        suspension, pending, holdTime = false, false, 0
        return
    end
    if suspension then
        local stick = vise.input.pad_axis(STICK)
        local target = 1
        if vise.input.is_down(REAR_KEY) or stick < -0.4 then
            target = -1
        end
        if target ~= poseTarget then pose(car, dict, target) end
    end
end)
