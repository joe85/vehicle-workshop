-- Optional empty pedestrian test area in the isolated profile.
local enabled=true
local call=vise.native.call; local x,y,z
local function sweep(player)

    local items = call("ITEMSETS::CREATE_ITEMSET", "b->i32", true)
    local count = call("ENTITY::_GET_ENTITIES_NEAR_POINT", "v3,f32,i32,i32->i32", x,y,z,45,items,1)
    local nearby = {}
    for i=0,count-1 do
        local item = call("ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET", "i32,i32->i32", i,items)
        table.insert(nearby,call("MISC::_GET_PED_FROM_INDEXED_ITEM", "i32->h", item))
    end
    call("ITEMSETS::DESTROY_ITEMSET", "i32->", items)
    -- Finish enumerating before changing the world. Always preserve the host.
    local cleared = 0
    for _,ped in nearby do
        if ped == player or not vise.native.handle_valid(ped)
            or not call("ENTITY::DOES_ENTITY_EXIST","h->b",ped)
            or call("PED::IS_PED_A_PLAYER","h->b",ped) then continue end
        if call("PED::IS_PED_IN_ANY_VEHICLE","h,b->b",ped,false) then continue end
        if call("ENTITY::IS_ENTITY_A_MISSION_ENTITY","h->b",ped)
            or call("PED::IS_PED_USING_ANY_SCENARIO","h,b->b",ped,true) then continue end
        call("ENTITY::SET_ENTITY_AS_MISSION_ENTITY","h,b,b->",ped,true,true)
        call("PED::DELETE_PED","buf->",buffer.fromstring(ped))
        cleared += 1
    end
    return cleared
end

local elapsed = 0
vise.on_tick(function(dt)
    if not vise.native.available() or not call("PLAYER::_IS_PLAYER_SPAWNED","->b") then return end
    if vise.input.just_pressed("P") then
        enabled=not enabled
        vise.log(enabled and "[DMC] Quiet on" or "[DMC] Quiet off")
    end
    if not enabled then return end
    local player = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(player) then return end
    local px,py,pz = call("ENTITY::GET_ENTITY_COORDS","h,b->v3",player,true)
    x,y,z=px,py,pz
    call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    call("PED::SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    call("PED::_SET_WANDERING_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    elapsed += dt
    if elapsed >= 0.5 then
        elapsed = 0
        local cleared = sweep(player)
        if cleared > 0 then vise.log("[DMC] cleared pedestrians/animals: " .. cleared) end
    end
end)
