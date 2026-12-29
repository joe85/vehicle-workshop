-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

local JUMP_IMPULSE_MPS = 11.5
local JUMP_COOLDOWN_S = 0.6
local KEY, PAD = "LCTRL", "L3"
local cooldown = 0

local function driverCar()
    local ped = call("PLAYER::GET_PLAYER_PED", "i32->h", 0)
    if not vise.native.handle_valid(ped)
        or not call("PED::IS_PED_IN_ANY_VEHICLE", "h,b->b", ped, false) then
        return
    end
    local car = call("PED::GET_VEHICLE_PED_IS_USING", "h,b->h", ped, false)
    if vise.native.handle_valid(car)
        and call("VEHICLE::GET_PED_IN_VEHICLE_SEAT", "h,i32->h", car, -1) == ped
        and models[call("ENTITY::GET_ENTITY_MODEL", "h->u64", car)] then
        return car
    end
end

vise.on_tick(function(dt)
    cooldown = math.max(0, cooldown - dt)
    if not vise.native.available() then return end
    local car = driverCar()
    if not car then return end

    local pressed = vise.input.just_pressed(KEY) or vise.input.pad_just_pressed(PAD)
    if not pressed or cooldown > 0 then return end

    local ok, on_wheels = pcall(call, "VEHICLE::IS_VEHICLE_ON_ALL_WHEELS", "h->b", car)
    if not ok or not on_wheels then return end

    local ok_v, vx, vy, vz = pcall(call, "ENTITY::GET_ENTITY_SPEED_VECTOR", "h,b->v3", car, false)
    if not ok_v then return end

    local ok_jump = pcall(
        call,
        "ENTITY::SET_ENTITY_VELOCITY",
        "h,v3->",
        car,
        vx,
        vy,
        math.max(vz + JUMP_IMPULSE_MPS, JUMP_IMPULSE_MPS)
    )
    if ok_jump then
        cooldown = JUMP_COOLDOWN_S
        vise.log("hydraulics: jump")
    end
end)
