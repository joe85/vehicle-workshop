-- Spawn only on request and on foot. The VISE spawner returns status, not a handle.
local call = vise.native.call
local model = vise.mm3_64("dmc12_gta5")
local request
local menuOpen=false
vise.events.on("dmc:menu",function(open) menuOpen=open end)
local function valid(h)
    return h and vise.native.handle_valid(h) and call("ENTITY::DOES_ENTITY_EXIST","h->b",h)
end
local function find(x,y,z,radius)
    local items=call("ITEMSETS::CREATE_ITEMSET","b->i32",true)
    local count=call("ENTITY::_GET_ENTITIES_NEAR_POINT","v3,f32,i32,i32->i32",x,y,z,radius,items,2)
    local found
    for i=0,count-1 do
        local item=call("ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET","i32,i32->i32",i,items)
        local v=call("MISC::_GET_VEHICLE_FROM_INDEXED_ITEM","i32->h",item)
        if valid(v) and call("ENTITY::GET_ENTITY_MODEL","h->u64",v)==model
            and not valid(call("VEHICLE::GET_PED_IN_VEHICLE_SEAT","h,i32->h",v,-1)) then
            found=v
            break
        end
    end
    call("ITEMSETS::DESTROY_ITEMSET","i32->",items)
    return found,count
end
local function finish(reason)
    vise.log("[DMC] "..reason)
    if request then call("STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED","u64->",model) end
    request=nil
end
vise.on_tick(function(dt)
    if not vise.native.available() then return end
    if not request and (menuOpen or not vise.input.just_pressed("U")) then return end
    local ped=call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not valid(ped) or call("PED::IS_PED_IN_ANY_VEHICLE","h,b->b",ped,false) then
        finish("Stand on foot in an open space")
        return
    end
    if not request then
        local x,y,z=call("ENTITY::GET_ENTITY_COORDS","h,b->v3",ped,true)
        local v=find(x,y,z,12)
        if v then
            call("PED::SET_PED_INTO_VEHICLE","h,h,i32->",ped,v,-1)
            return finish("Reused nearby DMC-12")
        end
        if not call("STREAMING::IS_MODEL_VALID","u64->b",model) then return finish("Model missing") end
        call("STREAMING::REQUEST_MODEL","u64->",model)
        request={ped=ped,age=0}
        return
    end
    local r=request
    r.age+=dt
    if r.age>12 or ped~=r.ped then return finish("Spawn cancelled") end
    if not r.x then
        if not call("STREAMING::HAS_MODEL_LOADED","u64->b",model) then return end
        r.x,r.y,r.z=call("ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS","h,v3->v3",ped,0,5,0.5)
        local _,count=find(r.x,r.y,r.z,3)
        if count>0 then return finish("Move to a clear area and press U again") end
        local yaw=call("ENTITY::GET_ENTITY_HEADING","h->f32",ped)
        if call("VISE::_CREATE_VEHICLE","u64,v3,f32->i32",model,r.x,r.y,r.z,yaw)~=1 then
            return finish("Spawner unavailable")
        end
        r.created=r.age
    elseif r.age-r.created>0.8 then
        local v=find(r.x,r.y,r.z,4)
        if v then
            call("PED::SET_PED_INTO_VEHICLE","h,h,i32->",ped,v,-1)
            finish("DMC-12 ready")
        end
    end
end)
