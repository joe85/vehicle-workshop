-- Only the spawner chooses a design. During play, follow the game's slot
-- through previews, purchases, removal, respray and restore.
local models = {
    -- WORKSHOP_MODELS
}
local call = vise.native.call
local slot = vise.joaat("livery")
local customSlot = 0x46268fee
local registered = {}
local function register(row)
    local purchase, label = row[1], row[2]
    if registered[purchase] then return end
    -- VISE _ITEM_INFO_ADD, _ITEM_SET_NAME and _ITEM_COST_SET. Only a
    -- successful private clone may be named and priced. No global store list.
    local template = 0x9fd61ece
    if call("0x5649534549494144", "u64,u64->i32", purchase, template) ~= 1 then return end
    if call("0x56495345494E414D", "u64,buf->i32", purchase, buffer.fromstring(label.."\0")) ~= 1 then return end
    local cost = call("0x5649534549435354", "u64,u64,u64->i32", purchase, 50, template)
    registered[purchase] = cost == 1 or cost == 2
end

local last, previous, elapsed, retry, refresh = nil, nil, 0, 0, 0
local grace = 0
vise.events.on("vise:vehicle_shop", function()
    grace = 120
    refresh = 0
end)
local function follow(car, options)
    if car ~= last then
        last, previous, retry = car, nil, 0
    end
    if retry <= 0 then
        retry = 3
        for _, row in pairs(options) do register(row) end
    end
    local item = call("VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE","h,u32->u32",car,customSlot)
    if not options[item] then
        -- Spawn and Restore Original Paint can use the ordinary livery slot.
        local original = call("VEHICLE::_GET_CURRENT_MOD_ITEM_IN_SLOT_ON_VEHICLE","h,u32->u32",car,slot)
        item = nil
        for _, row in pairs(options) do
            if original == row[3] then item = original break end
        end
    end
    if item ~= previous then
        previous, refresh = item, 0
    end
    -- A restore can rebuild the material without changing its item hash.
    if item and refresh <= 0 then
        call("VEHICLE::_PRELOAD_MOD_ITEM_ASSET","u32->",item)
        refresh = 1
    end
end

vise.on_tick(function(dt)
    elapsed += dt
    if elapsed < 0.15 then return end
    retry -= elapsed
    refresh -= elapsed
    grace -= elapsed
    elapsed = 0
    if not vise.native.available() then last = nil return end
    local ped = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    local car = nil
    if vise.native.handle_valid(ped) then
        car = call("PED::GET_VEHICLE_PED_IS_USING","h,b->h",ped,false)
    end
    -- Some shop cameras leave the player out of the driver's seat.
    if car and vise.native.handle_valid(car) then
        grace = math.max(grace, 3)
    elseif grace > 0 then
        car = last
    else
        last = nil
        return
    end
    if not car or not vise.native.handle_valid(car) then last = nil return end
    local options = models[call("ENTITY::GET_ENTITY_MODEL","h->u64",car)]
    if options then follow(car, options) else last = nil end
end)
