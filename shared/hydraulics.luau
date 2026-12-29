-- Vehicle Workshop, RAGE 1.0.2.1. Only converted models enter this table.
local call = vise.native.call
local models = {
    -- WORKSHOP_MODELS
}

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
    if not vise.native.available() then return end
    local car = driverCar()
    if not car then return end
end)
