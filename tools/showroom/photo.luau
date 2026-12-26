-- One action per DevBridge evaluation. photos.py supplies the validated model,
-- camera, action and framing. Resolve the live handle anew on every game tick.
local call = vise.native.call
local x, y, z = -6414, 4119, 36
local exteriorExposure = if night then 2.35 else .95
-- The Bulwark trailer is a stock construction prop. Only use proximity
-- while waiting for our spawn, then retain its exact 16-byte reference.
local board = vise.mm3_64("prop_am_signboard_01a")
local neon = vise.mm3_64("vw_neon01")
local wallY = 4122 - (if fleet then 24.75 else 9.9) + .008
local function wallObject(key)
    for _, mission in {true, false} do
        local obj = call("OBJECT::GET_CLOSEST_OBJECT_OF_TYPE","v3,f32,u64,u64,b->h",
                         x,wallY,z+2,18,key,0,mission)
        if vise.native.handle_valid(obj) and call("ENTITY::DOES_ENTITY_EXIST","h->b",obj)
            and call("ENTITY::GET_ENTITY_MODEL","h->u64",obj)==key then return obj end
    end
end
local function isBoard(obj)
    return vise.native.handle_valid(obj) and call("ENTITY::DOES_ENTITY_EXIST","h->b",obj)
        and call("ENTITY::GET_ENTITY_MODEL","h->u64",obj)==board
end
local function spawnedBoard()
    for _, mission in {true, false} do
        local obj = call("OBJECT::GET_CLOSEST_OBJECT_OF_TYPE","v3,f32,u64,u64,b->h",
                         x+2.7,y-5,z+.2,1.5,board,0,mission)
        if isBoard(obj) then return obj end
    end
end
local function findBoard()
    if not boardID or #boardID~=32 then return nil end
    local obj = string.gsub(boardID,"..",function(pair) return string.char(tonumber(pair,16)) end)
    if isBoard(obj) then return obj end
end
if action == "board-request" then
    assert(call("STREAMING::IS_MODEL_VALID","u64->b",board), "Unregistered message board")
    if not mural then
        assert(call("STREAMING::IS_MODEL_VALID","u64->b",neon), "Unregistered wall sign")
        call("STREAMING::REQUEST_MODEL","u64->",neon)
    end
    call("STREAMING::REQUEST_MODEL","u64->",board)
    return
end
if action == "wall-spawn" then
    local key = neon
    if not call("STREAMING::HAS_MODEL_LOADED","u64->b",key) then return false end
    if wallObject(key) then return true end
    local status = call("VISE::_CREATE_OBJECT","u64,v3,b->i32",key,x-.55,wallY,z+1.9,false)
    assert(status>=0, "Wall art creation refused")
    return status==1
end
if action == "wall-ready" then
    local wall = wallObject(neon)
    if not wall then return false end
    call("ENTITY::FREEZE_ENTITY_POSITION","h,b->",wall,true)
    return true
end
if action == "board-spawn" then
    if not call("STREAMING::HAS_MODEL_LOADED","u64->b",board) then return false end
    assert(not spawnedBoard(), "Message board spawn point occupied")
    local status = call("VISE::_CREATE_OBJECT","u64,v3,b->i32",board,x+2.7,y-5,z+.2,false)
    assert(status>=0, "Board creation refused")
    return status==1
end
if action == "board-ready" then
    local sign = spawnedBoard()
    if not sign then return false end
    call("ENTITY::FREEZE_ENTITY_POSITION","h,b->",sign,true)
    local id = ""
    for i=1,16 do id ..= string.format("%02x",string.byte(sign,i)) end
    return id
end
if action == "board-write" then
    local sign = assert(findBoard(), "Message board disappeared")
    -- The board consumes a loaded text label, not an arbitrary string.
    -- Borrow a VISE label just for this call and restore it on failure too.
    local key = vise.joaat("INTERACT_DEFUSE")
    local words = buffer.create(#message+1)
    buffer.writestring(words,0,message)
    assert(call("VISE::_SET_TEXT_LABEL","u32,buf->b",key,words), "Board label unavailable")
    local ok, err = pcall(call,"ENTITY::_SET_SIGN_TEXT_LABEL","h,i32,u32->",sign,0,key)
    call("VISE::_CLEAR_TEXT_LABEL","u32->b",key)
    assert(ok,err)
    return
end
if action == "board-remove" then
    local sign = findBoard()
    if sign then
        call("ENTITY::SET_ENTITY_VISIBLE","h,b->",sign,false)
        call("OBJECT::DELETE_OBJECT","buf->",buffer.fromstring(sign))
    end
    call("STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED","u64->",board)
    return
end
if action == "release" then
    call("STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED","u64->",model)
    return
end
assert(call("CAMERA::IS_CAM_RENDERING","i32->b",camera), "Bay camera inactive")
if action == "setup" then
    local actor = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET","h,v3,b,b,b,f32->",actor,x-7,y+8,z+1.1,false,false,false,0)
    call("CLOCK::SET_CLOCK_TIME","i32,i32,i32,b->",night and 0 or 12,night and 0 or 30,0,true)
    call("CLOCK::PAUSE_CLOCK","b->",true)
    call("MISC::SET_WEATHER_TYPE","u32,b,b,b,f32,b,b->",vise.joaat(night and "CLEAR" or "OVERCASTDARK"),true,true,true,0,false,false)
    call("MISC::SET_WIND_SPEED","f32->",0)
    local function set(name,value)
        assert(call("VISE::_SET_TIMECYCLE_VAR_OVERRIDE","u32,f32->b",vise.joaat(name),value),name)
    end
    -- Diffuse daylight from the open roof. Reduce direct shadows from
    -- the beams and lift the shaded side with bounced light.
    for name, value in {light_dir_mult=.01, indirect_light_sky_global_multiplier=.70,
                         indirect_light_multibounce_multiplier=1.35} do
        if night then
            call("VISE::_CLEAR_TIMECYCLE_VAR_OVERRIDE","u32->b",vise.joaat(name))
        else
            set(name,value)
        end
    end
    set("postfx_exposure",exteriorExposure)
    set("postfx_grad_bottom_col_mult",1)
    set("postfx_grad_top_col_mult",1)
    return
end
if action == "request" then
    assert(call("STREAMING::IS_MODEL_VALID","u64->b",model), "Unregistered vehicle")
    call("STREAMING::REQUEST_MODEL","u64->",model)
    return
end
if action == "bounds" then
    if not call("STREAMING::HAS_MODEL_LOADED","u64->b",model) then return false end
    local lo, hi = buffer.create(32), buffer.create(32)
    call("MISC::GET_MODEL_DIMENSIONS","u64,buf,buf->",model,lo,hi)
    local function vec(b)
        return {buffer.readf32(b,0),buffer.readf32(b,4),buffer.readf32(b,8)}
    end
    return {vec(lo),vec(hi)}
end
local function find()
    local items=call("ITEMSETS::CREATE_ITEMSET","b->i32",true)
    local count=call("ENTITY::_GET_ENTITIES_NEAR_POINT","v3,f32,i32,i32->i32",x,y,z,12,items,2)
    local found
    for i=0,count-1 do
        local item=call("ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET","i32,i32->i32",i,items)
        local car=call("MISC::_GET_VEHICLE_FROM_INDEXED_ITEM","i32->h",item)
        if vise.native.handle_valid(car) and call("ENTITY::DOES_ENTITY_EXIST","h->b",car)
            and call("ENTITY::GET_ENTITY_MODEL","h->u64",car)==model then
            found=car
        end
    end
    call("ITEMSETS::DESTROY_ITEMSET","i32->",items)
    return found,count
end
local car,count=find()
if action == "empty" then return count == 0 end
if action == "retired" then
    local ref = string.gsub(expected,"..",function(pair) return string.char(tonumber(pair,16)) end)
    return not call("ENTITY::DOES_ENTITY_EXIST","h->b",ref)
end

if action == "spawn" then
    assert(count == 0, "Vehicle already in bay")
    local status = call("VISE::_CREATE_VEHICLE","u64,v3,f32->i32",model,x,y,z+spawnHeight,math.rad(-39))
    assert(status >= 0, "Vehicle creation refused")
    return status == 1
end
if action == "found" and not car then return false end
assert(car, "Vehicle disappeared")
-- DevBridge evaluations are independent. Keep all 16 bytes of the entity
-- reference across calls, so a replacement of the same model is never deleted.
local id = ""
for i=1,16 do id ..= string.format("%02x",string.byte(car,i)) end
if action == "found" then
    assert(count == 1, "More than one vehicle in bay")
    return id
end
assert(id == expected, "Vehicle identity changed")
local function headlights(on)
    if not night or kind == "aircraft" then return end
    call("VEHICLE::SET_VEHICLE_FULLBEAM","h,b->",car,false)
    call("VEHICLE::SET_VEHICLE_LIGHTS","h,i32->",car,on and 2 or 1)
end
-- On this build the cabin uses script slots 0..3. A two-door car can
-- expose 0 and 2 only. Never send an open command to the hood or trunk.
local function doors(open, inspect)
    local count, ready = 0, true
    for i=0,3 do
        if call("VEHICLE::_DOES_VEHICLE_HAVE_DOOR","h,i32->b",car,i) then
            count += 1
            if inspect then
                local angle = call("VEHICLE::GET_VEHICLE_DOOR_ANGLE_RATIO","h,i32->f32",car,i)
                ready = ready and (if open then angle > 0.75 else angle < 0.05)
            elseif open then
                call("VEHICLE::SET_VEHICLE_DOOR_OPEN","h,i32,b,b->",car,i,false,true)
            else
                call("VEHICLE::SET_VEHICLE_DOOR_SHUT","h,i32,b->",car,i,true)
            end
        end
    end
    return count, ready
end
if action == "open" or action == "close" then
    assert(night and kind == "car")
    local n = doors(action == "open",false)
    return n
end
if action == "doors-ready" then
    local _,ready = doors(openDoors,true)
    return ready
end
if action == "remove" then
    headlights(false)
    call("ENTITY::FREEZE_ENTITY_POSITION","h,b->",car,false)
    call("VEHICLE::DELETE_VEHICLE","buf->",buffer.fromstring(car))
    return
end
if action == "clear" then
    -- The reduced host can defer destruction indefinitely. Move only this
    -- session's exact vehicle outside the scene before returning it to RAGE.
    call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET","h,v3,b,b,b,f32->",car,x+350,y+slot*30,z+4,false,false,false,0)
    call("ENTITY::SET_VEHICLE_AS_NO_LONGER_NEEDED","buf->",buffer.fromstring(car))
    return
end
if action == "settle" then
    call("VEHICLE::SET_VEHICLE_DIRT_LEVEL","h,f32->",car,0)
    if kind ~= "car" then
        -- Keep riderless bikes upright and avoid rotor/landing gear physics.
        call("ENTITY::FREEZE_ENTITY_POSITION","h,b->",car,true)
        call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET","h,v3,b,b,b,f32->",car,x,y,z+clearance,false,false,false,0)
        return true
    end
    return call("VEHICLE::SET_VEHICLE_ON_GROUND_PROPERLY","h,b,i32,b->b",car,true,0,true)
end
local px,py,pz = call("ENTITY::GET_ENTITY_COORDS","h,b->v3",car,true)
assert(math.abs(px-x)<0.25 and math.abs(py-y)<0.25 and pz>z and pz<z+5, "Outside bay")
if action == "freeze" then
    call("ENTITY::FREEZE_ENTITY_POSITION","h,b->",car,true)
    return true
end
if action == "illuminate" then
    headlights(true)
    return
end
local function bone(name)
    local i = call("ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME","h,u32->i32",car,vise.joaat(name))
    if i < 0 then return nil end
    local bx,by,bz = call("ENTITY::GET_WORLD_POSITION_OF_ENTITY_BONE","h,i32->v3",car,i)
    return {call("ENTITY::GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS","h,v3->v3",car,bx,by,bz)}
end
local function eye()
    local wheel,seat = bone("steeringwheel"),bone("seat_dside_f")
    -- Use wheel alignment for left- and right-hand drive. Limit the setback
    -- to keep the lens ahead of the seat back on short cabins.
    if wheel then
        local setback = seat and math.clamp(wheel[2]-seat[2]+0.23,0.38,0.53) or 0.46
        return wheel[1],wheel[2]-setback,wheel[3]+0.25
    end
    assert(seat,"No steering wheel or driver seat for the interior camera")
    return seat[1],seat[2]-0.18,seat[3]+0.61
end
local function cameraPosition()
    if not interior then return x+lateral,y+distance,z+height,math.pi end
    local dx,dy,dz = eye()
    local bx,by,bz = call("ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS","h,v3->v3",car,dx,dy,dz)
    return bx,by,bz,heading+(if dx > 0 then 0.10 else -0.10)
end
if action == "pose" then
    -- A light left on while the frozen car turns can retain its old beam
    -- transform. Relight only after the new heading has been acknowledged.
    headlights(false)
    if kind == "car" then
        call("VEHICLE::SET_VEHICLE_ENGINE_ON","h,b,b,b->",car,interior,true,false)
    end
    if kind == "car" then
        call("ENTITY::SET_ENTITY_HEADING","h,f32->",car,heading)
    else
        call("ENTITY::SET_ENTITY_ROTATION","h,v3,i32,b->",car,0,0,heading,2,true)
    end
    if openDoors then doors(true,false) end
    return
end
if action == "camera" then
    -- Sample the bones after the entity has turned, on a later game tick.
    local bx,by,bz,yaw = cameraPosition()
    local sign = assert(findBoard(), "Message board disappeared")
    call("ENTITY::SET_ENTITY_VISIBLE","h,b->",sign,not interior and not wide)
    if not interior and not wide then
        -- Turn the trailer 23 degrees toward the car (about 13 degrees
        -- relative to the lens). A small tilt keeps sky glare off the LEDs.
        -- Fit the 2.8 m wide, 3.71 m high prop on the ground in the 2:1 crop.
        local back = if kind=="aircraft" then 12 else 5
        local depth = distance + back
        local spread = 2*math.tan(math.rad(fov)/2)*16/9
        local width = depth*spread
        local scale = math.clamp((height-depth*math.tan(pitch)+width*.22)/3.82,.28,1)
        -- The LED panel sits forward of the trailer pivot.
        local sx = bx + (depth-1.25*scale)*spread*.46 - .93*scale
        call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET","h,v3,b,b,b,f32->",sign,sx,y-back,z-.07*scale,false,false,false,0)
        call("ENTITY::SET_ENTITY_ROTATION","h,v3,i32,b->",sign,math.rad(-4),0,math.rad(203),2,true)
        call("OBJECT::_SET_OBJECT_SCALE","h,f32->",sign,scale)
        if not mural then
            local span = (by-wallY)*spread
            local middle = bz-(by-wallY)*math.tan(pitch)
            local wall = assert(wallObject(neon), "Wall sign disappeared")
            local size = math.clamp(span*.117,.55,1.95)
            local wx = bx-span*.075
            local mount = math.clamp(middle+span*.184,z+.9,z+6.12)
            call("ENTITY::SET_ENTITY_COORDS_NO_OFFSET","h,v3,b,b,b,f32->",wall,wx,wallY,mount,false,false,false,0)
            call("OBJECT::_SET_OBJECT_SCALE","h,f32->",wall,size)
        end
    end
    call("CAMERA::SET_CAM_COORD","i32,v3,b->",camera,bx,by,bz,true)
    call("CAMERA::SET_CAM_ROT","i32,v3,i32,b->",camera,-pitch,0,yaw,2,true)
    call("CAMERA::SET_CAM_NEAR_CLIP","i32,f32->",camera,interior and 0.035 or 0.12)
    call("CAMERA::SET_CAM_FOV","i32,f32->",camera,fov)
    local exposure = if interior then (if night then 3 else 2.65) else exteriorExposure
    assert(call("VISE::_SET_TIMECYCLE_VAR_OVERRIDE","u32,f32->b",vise.joaat("postfx_exposure"),exposure))
    return
end
assert(action == "check")
if night then
    assert(call("CLOCK::GET_CLOCK_HOURS","->i32") == 0 and
        call("CLOCK::GET_CLOCK_MINUTES","->i32") == 0, "Night clock changed")
end
local cx,cy,cz = call("CAMERA::GET_CAM_COORD","i32->v3",camera)
local actual = call("ENTITY::GET_ENTITY_HEADING","h->f32",car)
local bx,by,bz = cameraPosition()
if openDoors then
    local _,ready = doors(true,true)
    if not ready then return false end
end
return math.cos(actual-heading)>0.9999 and math.abs(cx-bx)<0.02
    and math.abs(cy-by)<0.02 and math.abs(cz-bz)<0.02
    and math.abs(call("CAMERA::GET_CAM_FOV","i32->f32",camera)-fov)<0.05
