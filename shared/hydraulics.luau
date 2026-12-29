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
local force_mode = false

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
    if supported then return car end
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

local function holdAttitude(car, dt)
    local stick_x = vise.input.pad_axis("LX")
    local stick_y = vise.input.pad_axis(STICK)
    local pitch_target, roll_target = 0, 0
    local active = false
    if vise.input.is_down(FRONT_KEY) or stick_y > 0.3 then
        pitch_target, active = HOLD_PITCH, true
    elseif vise.input.is_down(REAR_KEY) or stick_y < -0.3 then
        pitch_target, active = -HOLD_PITCH, true
    end
    if stick_x > 0.3 then
        roll_target, active = HOLD_ROLL, true
    elseif stick_x < -0.3 then
        roll_target, active = -HOLD_ROLL, true
    end
    if not active then return end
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

vise.on_tick(function(dt)
    cooldown = math.max(0, cooldown - dt)
    if not vise.native.available() then return end
    local car = driverCar()
    if not car then return end
    local front = vise.input.just_pressed(FRONT_KEY)
    local rear = vise.input.just_pressed(REAR_KEY)
    if cooldown <= 0 and (front or rear) then
        jump(car, front and 1 or -1)
        return
    end
    local pressed = vise.input.just_pressed(KEY) or vise.input.pad_just_pressed(PAD)
    if pressed and cooldown <= 0 then jump(car) end
    if vise.input.pad_just_pressed("R3") then
        force_mode = not force_mode
        vise.log("hydraulics: force mode " .. tostring(force_mode))
    end
    if vise.input.is_down(KEY) or vise.input.pad_is_down(PAD) then
        if force_mode then
            holdForce(car)
        else
            holdAttitude(car, dt)
        end
    end
end)
