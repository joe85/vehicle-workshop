-- Private photo profiles only. Type 1 includes animals and dead peds.
local call = vise.native.call
local x, y, z = -6414, 4122, 36
local function sweep(player)
    -- Wind speed sets a lower bound on this build. Clear nearby effects
    -- during the shoot even when weather continues to drive ambient litter.
    call("GRAPHICS::REMOVE_PARTICLE_FX_IN_RANGE","v3,f32->",x,y,z,28)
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
        call("ENTITY::SET_ENTITY_VISIBLE","h,b->",ped,false)
        if call("ENTITY::IS_ENTITY_A_MISSION_ENTITY","h->b",ped)
            or call("PED::IS_PED_USING_ANY_SCENARIO","h,b->b",ped,true) then continue end
        call("ENTITY::SET_ENTITY_AS_MISSION_ENTITY","h,b,b->",ped,true,true)
        call("PED::DELETE_PED","buf->",buffer.fromstring(ped))
        cleared += 1
    end
    return cleared
end

if sweepNow then
    local player = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    assert(vise.native.handle_valid(player), "Missing showroom player")
    return sweep(player)
end

-- The prop shader is matte. Light the actual tubes and the surrounding
-- surfaces in world space, with separate ranges for the halo and spill.
local glow
local function locateSign()
    glow = nil
    if call("CLOCK::GET_CLOCK_HOURS","->i32") ~= 0 then return end
    local fov = call("CAMERA::GET_FINAL_RENDERED_CAM_FOV","->f32")
    if fov > 70 then return end -- driver's camera
    local model = vise.mm3_64("vw_neon01")
    for _,mission in {true,false} do
        local obj = call("OBJECT::GET_CLOSEST_OBJECT_OF_TYPE","v3,f32,u64,u64,b->h",
                         x,y-15,z+2,22,model,0,mission)
        if not vise.native.handle_valid(obj) or not call("ENTITY::DOES_ENTITY_EXIST","h->b",obj)
            or call("ENTITY::GET_ENTITY_MODEL","h->u64",obj)~=model then continue end
        local sx,sy,sz = call("ENTITY::GET_ENTITY_COORDS","h,b->v3",obj,true)
        local _,cy = call("CAMERA::GET_FINAL_RENDERED_CAM_COORD","->v3")
        local span = (cy-sy)*2*math.tan(math.rad(fov)/2)*16/9
        glow = {sx,sy,sz,math.clamp(span*.117,.55,1.95)}
        return
    end
end
local function illuminate()
    local sx,sy,sz,size = table.unpack(glow)
    local function lamp(px,py,pz,g,b,r,power)
        call("GRAPHICS::DRAW_LIGHT_WITH_RANGE","v3,i32,i32,i32,f32,f32->",px,py,pz,255,g,b,r,power)
    end
    for i=-5,5 do
        lamp(sx+i*.35*size,sy+.41*size,sz,233,20,.72*size,.64*size*size)
    end
    for _,i in {-1,1} do
        lamp(sx+i*1.34*size,sy+1.1*size,sz+.48*size,217,12,6.9*size,3.7*size*size)
    end
    -- A bounced highlight on the far side of the bay, including the
    -- larger fleet room where the wall itself is over 20 metres away.
    lamp(x-4.15,y-5.25,z+3.24,222,42,6.1,1.6)
end

local elapsed = 0
vise.on_tick(function(dt)
    if not vise.native.available() or not call("PLAYER::_IS_PLAYER_SPAWNED","->b") then return end
    local player = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(player) then return end
    local px,py,pz = call("ENTITY::GET_ENTITY_COORDS","h,b->v3",player,true)
    if (px-x)^2 + (py-y)^2 + (pz-z)^2 > 45^2 then return end
    call("PED::SET_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    call("PED::SET_SCENARIO_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    call("PED::_SET_WANDERING_PED_DENSITY_MULTIPLIER_THIS_FRAME","f32->",0)
    elapsed += dt
    if elapsed >= 0.15 then
        elapsed = 0
        locateSign()
        local cleared = sweep(player)
        if cleared > 0 then vise.log("[photos] cleared pedestrians/animals: " .. cleared) end
    end
    if glow then illuminate() end
end)
