-- Private test session only. Never apply protection to the vehicle.
local call=vise.native.call
local enabled,protected,notice=false,nil,0
local function release()
    if protected and vise.native.available() and vise.native.handle_valid(protected)
        and call("ENTITY::DOES_ENTITY_EXIST","h->b",protected) then
        call("ENTITY::SET_ENTITY_INVINCIBLE","h,b->",protected,false)
    end
    protected=nil
end
local function toggle()
    enabled=not enabled
    notice=3
    vise.log("[DMC] Character god mode "..(enabled and "ON" or "OFF"))
end
vise.on_unload(release)
vise.events.on("dmc:protect",function()
    if not enabled then toggle() end
end)
vise.on_tick(function(dt)
    notice=math.max(0,notice-dt)
    if not vise.native.available() then return end
    if vise.input.just_pressed("F7") then toggle() end
    if not enabled then
        if protected then release() end
        return
    end
    local ped=call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(ped) then return end
    if protected~=ped then
        release()
        protected=ped
    end
    if call("ENTITY::GET_ENTITY_CAN_BE_DAMAGED","h->b",ped) then
        call("ENTITY::SET_ENTITY_INVINCIBLE","h,b->",ped,true)
    end
end)
vise.ui.on_hud(function()
    if notice<=0 then return end
    vise.ui.draw_rect(34,296,330,30,.025,.038,.055,.91,5)
    vise.ui.draw_text(48,303,"F7   Character god mode   "..(enabled and "ON" or "OFF"),.4,.95,1,1)
end)
