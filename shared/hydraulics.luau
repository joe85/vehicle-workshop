-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

local JUMP_IMPULSE_MPS = 5.0
local JUMP_COOLDOWN_S = 0.6
local KEY, PAD = "LCTRL", "L3"
local CLIP = vise.joaat("hydraulics")
local cooldown = 0
local lastPlay, playFailed = 0, false
local activeCar, activeDict, bouncing, clipMissing = nil, nil, false, false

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

local function params(dict)
    local buf = buffer.create(0x90)
    buffer.writeu32(buf, 0x08, dict)
    buffer.writeu32(buf, 0x0C, CLIP)
    buffer.writef32(buf, 0x10, 0)
    buffer.writef32(buf, 0x14, 1)
    buffer.writef32(buf, 0x18, 1)
    buffer.writef32(buf, 0x20, 0.1)
    buffer.writef32(buf, 0x24, 0.1)
    buffer.writei32(buf, 0x28, -1)
    buffer.writef32(buf, 0x50, -1)
    return buf
end

local function stop()
    if activeCar and bouncing then
        pcall(call, "ENTITY::STOP_ENTITY_ANIM", "h,u32,u32,f32->", activeCar, activeDict, CLIP, 0.15)
    end
    activeCar, activeDict, bouncing = nil, nil, false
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
    if ok_jump then
        cooldown = JUMP_COOLDOWN_S
        vise.log("hydraulics: jump")
    end
end

vise.on_tick(function(dt)
    cooldown = math.max(0, cooldown - dt)
    lastPlay = math.max(0, lastPlay - dt)
    if not vise.native.available() then return end
    local car, dict = driverCar()
    if not car then
        stop()
        return
    end
    if car ~= activeCar then
        stop()
        activeCar, activeDict = car, dict
    end

    local pressed = vise.input.just_pressed(KEY) or vise.input.pad_just_pressed(PAD)
    if pressed and cooldown <= 0 then jump(car) end

    local held = vise.input.is_down(KEY) or vise.input.pad_is_down(PAD)
    if held then
        pcall(call, "STREAMING::REQUEST_ANIM_DICT", "u32->", dict)
        local ok, loaded = pcall(call, "STREAMING::HAS_ANIM_DICT_LOADED", "u32->b", dict)
        if ok and loaded then
            clipMissing = false
            local playing = false
            if bouncing then
                local ok_p, is_playing = pcall(
                    call, "ENTITY::IS_ENTITY_PLAYING_ANIM", "h,u32,u32,i32->b", car, dict, CLIP, 1
                )
                playing = ok_p and is_playing
            end
            if not playing and lastPlay <= 0 then
                local ok_play = pcall(call, "TASK::PLAY_ENTITY_SCRIPTED_ANIM", "h,buf->", car, params(dict))
                if ok_play then
                    bouncing, playFailed, lastPlay = true, false, 0.25
                else
                    bouncing = false
                    if not playFailed then
                        playFailed = true
                        vise.log("hydraulics: playback failed")
                    end
                end
            end
        elseif not clipMissing then
            clipMissing = true
            vise.log("hydraulics: clip unavailable")
        end
    elseif bouncing then
        stop()
    end
end)
