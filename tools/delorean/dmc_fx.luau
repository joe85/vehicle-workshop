-- DMC-12 effects. All distances are in the converted car's local frame.
-- Keep the renderer independent of the controller and the wheel rig.
local call=vise.native.call
local model=vise.mm3_64("dmc12_gta5")
local car,t,hover,fold=nil,0,0,0
local charge,signal,burst,pending=0,0,0,false
local ignition=0
local tracks={}
local trailTime=0
local sprites={}
vise.events.on("dmc:flight",function() hover=.18 end)
vise.events.on("dmc:charge",function(mph)
    signal=.12
    charge=math.clamp((mph-55)/25,0,1)
    ignition=math.clamp((mph-65)/15,0,1)
end)
vise.events.on("dmc:jump",function() pending=true end)

local function point(x,y,z)
    return call("ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS","h,v3->v3",car,x,y,z)
end
local function worldLight(x,y,z,r,g,b,range,power)
    call("GRAPHICS::DRAW_LIGHT_WITH_RANGE","v3,i32,i32,i32,f32,f32->",x,y,z,r,g,b,range,power)
end
local function light(x,y,z,r,g,b,range,power)
    local a,c,d=point(x,y,z)
    worldLight(a,c,d,r,g,b,range,power)
end
-- Never start a game particle emitter here. The bonfire effect was present
-- during a damage incident. Only submit light draws and overlay graphics.
local function reset()
    table.clear(sprites)
    table.clear(tracks)
    trailTime,ignition=0,0
    hover,fold,signal,charge,burst,car,pending=0,0,0,0,0,nil,false
end
vise.on_unload(reset)

-- Generate soft flame shapes once. Tint and animate the layers independently
-- so that the light on the road and the visible flame fade together.
local ui=vise.ui
local function makeSprite(phase)
    local size=40
    local id=ui.canvas_create(size,size)
    if not id then return end
    local pixels=buffer.create(size*size*4)
    for y=0,size-1 do
        local h=1-(y+.5)/size
        for x=0,size-1 do
            local u=2*(x+.5)/size-1
            local r=math.max(0,1-u*u-(2*h-1)^2)
            local red,green,blue,alpha=1,1,1,r^4
            if phase then
                local a=u+h*(.19*math.sin(11*h+phase)+.12*math.sin(21*h-phase))
                local tongues=.17*math.sin(13*a+7*h+phase)+.085*math.cos(28*a-18*h-phase*2)
                local heat=math.clamp((1-h-math.abs(a)+tongues)*1.65,0,1)
                green=.18+.82*heat
                blue=heat^3*.92
                alpha=math.min(1,heat*4,r*6,h*11)
            end
            local i=4*(x+y*size)
            buffer.writeu8(pixels,i,255*red)
            buffer.writeu8(pixels,i+1,255*green)
            buffer.writeu8(pixels,i+2,255*blue)
            buffer.writeu8(pixels,i+3,255*alpha)
        end
    end
    if ui.canvas_update(id,pixels) then return id end
    ui.canvas_destroy(id)
end
local glow=makeSprite(nil)
local flames={}
for i=1,6 do flames[i]=makeSprite(i*math.pi/3) end
local bx,by=buffer.create(8),buffer.create(8)
local cx,cy,cz,focal
local function project(x,y,z)
    local distance=math.sqrt((x-cx)^2+(y-cy)^2+(z-cz)^2)
    if distance<1.4 or distance>65 then return end
    if call("GRAPHICS::GET_SCREEN_COORD_FROM_WORLD_COORD","v3,buf,buf->b",x,y,z,bx,by) then
        return buffer.readf32(bx,0),buffer.readf32(by,0),focal/distance
    end
end
local function stamp(id,x,y,w,h,r,g,b,a)
    if id and a>0 then table.insert(sprites,{id,x,y,w,h,r,g,b,a}) end
end
ui.on_hud(function()
    if #sprites==0 then return end
    local w,h=ui.viewport_size()
    for _,p in sprites do
        local sw,sh=p[4]*h,p[5]*h
        ui.canvas_draw(p[1],p[2]*w-sw*.5,p[3]*h-sh*.5,sw,sh,p[6],p[7],p[8],p[9])
    end
end)

local function flame(x,y,z,size,intensity,index)
    local u,v,s=project(x,y,z)
    if not u then return end
    s*=size
    local frame=math.floor(t*24+index*3.71)%6+1
    stamp(glow,u,v,3*s,2.7*s,1,.26,.035,.47*intensity)
    stamp(flames[frame],u,v,s,s*(1+.18*math.sin(t*25+index)),1,1,1,intensity)
    stamp(glow,u,v+.18*s,s,s*.75,1,.95,.68,intensity)
end
local function sparkShower(power)
    for _,side in {-1,1} do
        for i=1,28 do
            local age=(t*(1.9+(i%5)*.31)+i*.618)%1
            local x,y,z=point(side*(.95+age*(.65+.45*math.sin(i*23))),
                -1.73-age*(1.3+i%4),.16+age*(.5+(i%7)*.57)-1.7*age*age)
            local u,v,s=project(x,y,z)
            if u then
                local a=power*(1-age)
                stamp(glow,u,v,.23*s,.19*s,1,.37,.08,.76*a)
                stamp(glow,u,v,.06*s,.09*s,1,.96,.78,a)
            end
        end
    end
end

-- Follow the strip around the B pillar, wheel arch and rear corners.
local path={
    {0,-.8,1.17},{.2,-.8,1.17},{.41,-.8,1.17},{.59,-.8,1.14},{.76,-.8,1.02},
    {.9,-.8,.89},
    {.98,-.88,.74},
    {.995,-1.08,.715},
    {.987,-1.28,.71},
    {.97,-1.48,.71},
    {.97,-1.64,.65},
    {1.01,-1.74,.50},{1.015,-1.84,.34},
    {.94,-1.93,.197},{.77,-1.96,.105},{.59,-1.96,.1}}
local function coils(amount)
 for i,p in path do
    local power=amount*(22+3.5*math.sin(t*22-i))
    light(p[1],p[2],p[3],56,152,255,.218,power)
    if i>1 then
        light(-p[1],p[2],p[3],56,152,255,.218,power)
        local q=path[i-1]
        for _,s in {-1,1} do
           light(s*(q[1]+p[1])*.5,(q[2]+p[2])*.5,(q[3]+p[3])*.5,64,158,255,.19,power*.78)
        end
    end
 end
 for i=-4,4 do light(i*.19,2.287,.33,80,176,255,.32,amount*14) end
end
local function hoverLights()
    local power=fold*fold
    -- Six gold highlights per rim illuminate the radial spokes.
    for _,s in {-1,1} do
      for _,y in {1.27,-1.18} do
       for i=1,6 do
        local a=i*math.pi/3
        light(s*.71+.122*math.cos(a),y+.122*math.sin(a),.005,255,204,42,.26,14*power)
       end
       light(s*.71,y,-.18,255,193,57,4,3.5*power)
      end
      light(s*.19,.35+(math.floor(t*7)%5)*.095,-.16,23,255,73,.19,2*power)
      light(s*.47,-.65,-.065,18,255,82,.21,.6*power)
      light(s*.66,.53,-.08,18,255,82,.21,.6*power)
    end
end

-- Keep the glowing tire lines in the chase camera during the run-up.
-- The jump takes one final sample and leaves them fixed in world space.
local function sampleTracks()
    local n=0
    for _,side in {-1,1} do
        for i=0,8 do
            n+=1
            local p=tracks[n] or {}
            p[1],p[2],p[3]=point(side*.75,-1.95-.38*i,.05)
            tracks[n]=p
        end
    end
end

local function chargeEffects(dt)
    cx,cy,cz=call("CAMERA::GET_FINAL_RENDERED_CAM_COORD","->v3")
    local fov=call("CAMERA::GET_FINAL_RENDERED_CAM_FOV","->f32")
    focal=.5/math.tan(math.rad(math.clamp(fov,30,110))*.5)
    local lx,ly,lz=call("ENTITY::GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS","h,v3->v3",car,cx,cy,cz)
    local outside=math.abs(lx)>1.1 or math.abs(ly)>2.3 or lz>1.6
    if signal<=0 then charge,ignition=0,0 end
    if pending then
        pending=false
        burst=.85
        charge,ignition,signal=0,0,0
        sampleTracks()
        trailTime=1.5
    elseif ignition>0 then
        trailTime=0
        sampleTracks()
    end
    local power=math.max(charge,math.min(1,burst*2))
    if power>0 then coils(power) end
    if power>=.2 then
        if outside and (ly<1 or math.abs(lx)>2) then sparkShower(power) end
        for _,side in {-1,1} do
            light(side*.84,-1.87,.08,255,102,16,1.65,power*(4+math.sin(t*44)))
            light(side*1.6,.55,.8,100,160,255,2.7,power*2)
        end
    end
    local flare=math.max(ignition,(burst-.54)/.31)
    if flare>0 then
        local a=math.min(1,flare)
        local x,y,z=point(0,3.55,.65)
        worldLight(x,y,z,255,103,36,5,40*a)
        if outside then
            if ly>0 or math.abs(lx)>2.4 or lz>3.5 then
                flame(x,y,z,1.85,a,0)
                local u,v,s=project(x,y,z)
                if u then stamp(glow,u,v,s*2.2,s*1.4,1,.97,.83,a) end
            else
                -- A chase camera sees the edges of the flash past the hood.
                -- Leave the center clear so it never paints over the driver.
                for _,side in {-1,1} do
                    local px,py,pz=point(side*(1.85+.8*(1-a)),3.55,.85)
                    flame(px,py,pz,1.1,a,side)
                end
            end
        end
    end
    if trailTime>0 or ignition>0 then
        local intensity=math.max(ignition,math.min(1,trailTime*1.7))
        for i,p in tracks do
            worldLight(p[1],p[2],p[3],255,97,18,.85,intensity*(6+math.sin(t*29+i)))
            if outside and (ly<0 or math.abs(lx)>2.4 or lz>3.5) then
                flame(p[1],p[2],p[3]+.19,.68,intensity,i)
            end
        end
        trailTime=math.max(0,trailTime-dt)
    elseif #tracks>0 then
        table.clear(tracks)
    end
    burst=math.max(0,burst-dt)
    signal=math.max(0,signal-dt)
end
local function tick(dt)
    table.clear(sprites)
    t+=dt
    if not vise.native.available() then return end
    if hover<=0 and fold==0 and signal<=0 and burst<=0 and not pending
        and trailTime==0 and ignition==0 then car=nil;return end
    local ped=call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(ped) then return reset() end
    local v=call("PED::GET_VEHICLE_PED_IS_USING","h,b->h",ped,false)
    if (car and car~=v) or not vise.native.handle_valid(v)
        or not call("ENTITY::DOES_ENTITY_EXIST","h->b",v)
        or call("ENTITY::GET_ENTITY_MODEL","h->u64",v)~=model
        or call("VEHICLE::GET_PED_IN_VEHICLE_SEAT","h,i32->h",v,-1)~=ped then return reset() end
    car=v
    fold=math.clamp(fold+(hover>0 and 1.2 or -3.5)*dt,0,1)
    hover=math.max(0,hover-dt)
    if fold>.48 then hoverLights() end
    if pending or signal>0 or burst>0 or trailTime>0 or ignition>0 then
        chargeEffects(dt)
    end
end

local failed=false
vise.log("[DMC FX] Charge at 55, sparks at 60, flare and trails at 65 MPH")
vise.on_tick(function(dt)
    if failed then return end
    local ok,err=pcall(tick,dt)
    if not ok then
        reset()
        failed=true
        vise.log("[DMC FX] "..tostring(err))
    end
end)
