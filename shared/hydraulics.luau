-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

local JUMP_IMPULSE_MPS = 5.0
local JUMP_CAP_MPS = 6.0
local JUMP_COOLDOWN_S = 0.6
local KEY, PAD = "LCTRL", "L3"
local FRONT_KEY, REAR_KEY, STICK = "PAGEUP", "PAGEDOWN", "LY"
local HOLD_PITCH, HOLD_ROLL = 0.22, 0.22
local cooldown = 0
local plugin_ready, plugin_active, hydraulics_enabled = false, false, true
local slam_on = false
local clock, last_l3 = 0, -10
local DOUBLE_TAP_S = 0.28
local pending_jump, pending_forced = false, 0
local l3_was_down = false
vise.log("hydraulics: suspension hold default")
vise.events.on("workshop:hydraulics:ready", function() plugin_ready = true end)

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
        pitch_delta = HOLD_PITCH
    end
    if forced == -1 or vise.input.is_down(REAR_KEY) or stick_y < -0.3 then
        pitch_delta = -HOLD_PITCH
    end
    -- SET_ENTITY_ROTATION roll is top-right positive (right side down); negate
    -- so pushing the stick right lifts the right side, same as the hold.
    if stick_x > 0.3 then roll_delta = -HOLD_ROLL end
    if stick_x < -0.3 then roll_delta = HOLD_ROLL end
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
    local vz_next = math.min(math.max(vz + JUMP_IMPULSE_MPS, JUMP_IMPULSE_MPS), JUMP_CAP_MPS)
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

local function emitHold(active, pitch, roll, slam)
    if not plugin_ready then return end
    if not active then
        if plugin_active then
            plugin_active = false
            vise.events.emit("workshop:hydraulics", { active = false, slam = false })
        end
        return
    end
    plugin_active = true
    vise.events.emit("workshop:hydraulics", {
        active = true,
        mode = "suspension",
        slam = slam or false,
        pitch = pitch,
        roll = roll,
    })
end

vise.events.on("workshop:hydraulics:set_mode", function(data)
    hydraulics_enabled = not (data and data.mode == "off")
    if not hydraulics_enabled then
        slam_on = false
        last_l3 = -10
        emitHold(false)
    end
    vise.log("hydraulics: " .. (hydraulics_enabled and "suspension" or "off"))
end)

vise.on_tick(function(dt)
    cooldown = math.max(0, cooldown - dt)
    clock = clock + dt
    if not vise.native.available() then return end
    local car = driverCar()
    if not car then
        pending_jump = false
        l3_was_down = false
        last_l3 = -10
        emitHold(false)
        return
    end
    if not hydraulics_enabled then
        emitHold(false)
        return
    end
    -- Restore stock suspension first, then impulse on the next tick: taking off
    -- with one side raised is what produced the roll/kickflip.
    if pending_jump then
        pending_jump = false
        if cooldown <= 0 then jump(car, pending_forced) end
        return
    end
    local l3_down = vise.input.pad_is_down(PAD)
    local l3_press = l3_down and not l3_was_down
    l3_was_down = l3_down
    if l3_press then
        if clock - last_l3 <= DOUBLE_TAP_S then
            slam_on = not slam_on
            last_l3 = -10
            vise.log("hydraulics: slam " .. (slam_on and "on" or "off"))
        else
            last_l3 = clock
        end
    end
    local front = vise.input.just_pressed(FRONT_KEY)
    local rear = vise.input.just_pressed(REAR_KEY)
    if cooldown <= 0 and (front or rear) then
        pending_jump, pending_forced = true, front and 1 or -1
        emitHold(false)
        return
    end
    local pressed = vise.input.just_pressed(KEY) or l3_press
    if pressed and cooldown <= 0 then
        pending_jump, pending_forced = true, 0
        emitHold(false)
        return
    end
    local held = l3_down or vise.input.is_down(KEY)
    if held or slam_on then
        local pitch, roll = 0, 0
        if held then pitch, roll = attitudeTarget() end
        emitHold(true, pitch, roll, slam_on)
    else
        emitHold(false)
    end
end)
