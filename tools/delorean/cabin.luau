-- Cabin renderer for the private time machine. Lights follow the converted
-- hardware. The original mod's blank digit quads get projected readouts.
local call,ui=vise.native.call,vise.ui
local model=vise.mm3_64("dmc12_gta5")
local panel,car,dome,lastDome,t=nil,nil,false,false,0
local lines={}
local bx,by=buffer.create(8),buffer.create(8)
vise.events.on("dmc:panel",function(data) panel=data end)
local menuOpen=false
vise.events.on("dmc:menu",function(open) menuOpen=open end)

local function point(x,y,z)
    return call("ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS","h,v3->v3",car,x,y,z)
end
local function light(x,y,z,r,g,b,range,power)
    local a,c,d=point(x,y,z)
    call("GRAPHICS::DRAW_LIGHT_WITH_RANGE","v3,i32,i32,i32,f32,f32->",a,c,d,r,g,b,range,power)
end
local function lamp(enable)
    if enable==lastDome then return end
    if car and vise.native.handle_valid(car) and call("ENTITY::DOES_ENTITY_EXIST","h->b",car) then
        call("VEHICLE::SET_VEHICLE_INTERIORLIGHT","h,b->",car,enable)
    end
    lastDome=enable
end
local function clear()
    table.clear(lines)
    lamp(false)
    car,dome,panel=nil,false,nil
end
vise.on_unload(clear)

-- Character strokes in a unit cell, including diagonals for month labels.
local segments={
    a={0,0,1,0}, b={1,0,1,.5}, c={1,.5,1,1}, d={0,1,1,1},
    e={0,.5,0,1}, f={0,0,0,.5}, g={0,.5,1,.5},
    h={0,0,.5,.5}, i={1,0,.5,.5}, j={0,1,.5,.5}, k={1,1,.5,.5},
    l={.5,0,.5,1}, m={0,.5,.5,1}, n={1,.5,.5,1}
}
local glyph={
    ["0"]="abcdef",["1"]="bc",["2"]="abdeg",["3"]="abcdg",["4"]="bcfg",
    ["5"]="acdfg",["6"]="acdefg",["7"]="abc",["8"]="abcdefg",["9"]="abcdfg",
    ["-"]="g",A="abcefg",B="abcdgl",C="adef",D="abcdl",E="adefg",F="aefg",
    G="acdef",J="bcde",L="def",M="bcefhi",N="bcefhk",O="abcdef",P="abefg",
    R="abefgk",S="acdfg",T="al",U="bcdef",V="bfmn",Y="hil"
}
local red,green,amber={1,.14,.055},{.14,1,.32},{1,.62,.065}
local function project(x,y,z)
    local a,b,c=point(x,y,z)
    if call("GRAPHICS::GET_SCREEN_COORD_FROM_WORLD_COORD","v3,buf,buf->b",a,b,c,bx,by) then
        return buffer.readf32(bx,0),buffer.readf32(by,0)
    end
end
local function field(text,x,y,z,width,height,color,slope)
    local u,v=project(x,y,z)
    local r,s=project(x+width,y+slope*width,z+.007*width)
    local l,b=project(x,y-.086*height,z-height)
    if not u or not r or not l or r<=u or b<=v then return end
    local function vertex(i,px,py)
        local dx=(i-1+.14+.72*px)/#text
        local dy=.1+.8*py
        return u+dx*(r-u)+dy*(l-u),v+dx*(s-v)+dy*(b-v)
    end
    for i=1,#text do
        local strokes=glyph[text:sub(i,i)] or ""
        for j=1,#strokes do
            local seg=segments[strokes:sub(j,j)]
            local x1,y1=vertex(i,seg[1],seg[2])
            local x2,y2=vertex(i,seg[3],seg[4])
            table.insert(lines,{x1,y1,x2,y2,color,(b-v)*.086})
        end
    end
end
local fields={{1,3,-.123,.0402},{5,6,-.0739,.0261},{8,11,-.0363,.0531},
              {15,16,.0329,.0244},{18,19,.0688,.0244}}
local function row(text,index,color)
    if not text then return end
    for _,f in fields do
        local x=f[3]
        field(text:sub(f[1],f[2]),x-.00245*index,.3342-(x+.123)*.131-.0204*index,
              .6543+(x+.123)*.007-.0401*index,f[4],.0186,color,-.131)
    end
end
local ice={.64,.91,1}
local function capacitor(f,armed)
    local x,y=project(-.0058,-.8574,.72)
    if not x then return end
    for _,p in {{-.0783,.7834},{.0679,.7834},{-.0058,.634}} do
        local u,v=project(p[1],-.8226,p[2])
        if u then
            local dx,dy=x-u,y-v
            local w=math.sqrt(dx*dx+dy*dy)*.038
            table.insert(lines,{u,v,x,y,{.19,.51,.79},w})
            local head,tail=math.min(1,f*1.38),math.max(0,f*1.38-.38)
            table.insert(lines,{u+dx*tail,v+dy*tail,u+dx*head,v+dy*head,ice,w*(armed and 2 or 1.5)})
        end
    end
end
ui.on_hud(function()
    if #lines==0 then return end
    local w,h=ui.viewport_size()
    for _,p in lines do
        local c=p[5]
        local width=math.max(1,p[6]*h)
        local x,y,r,s=p[1]*w,p[2]*h,p[3]*w,p[4]*h
        ui.draw_line(x,y,r,s,c[1],c[2],c[3],.22,width*2.7)
        ui.draw_line(x,y,r,s,c[1],c[2],c[3],1,width)
    end
end)

local function tick(dt)
    table.clear(lines)
    if not vise.native.available() then return end
    local ped=call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(ped) then return clear() end
    local v=call("PED::GET_VEHICLE_PED_IS_USING","h,b->h",ped,false)
    if not vise.native.handle_valid(v) or call("ENTITY::GET_ENTITY_MODEL","h->u64",v)~=model
        or call("VEHICLE::GET_PED_IN_VEHICLE_SEAT","h,i32->h",v,-1)~=ped then
        return clear()
    end
    if car and car~=v then clear() end
    car=v
    t+=dt
    if not menuOpen and vise.input.just_pressed("I") then dome=not dome end
    lamp(dome or (panel and panel.doors) or false)
    if lastDome then light(0,-.26,.88,255,220,168,1.12,1.1) end
    local armed=panel and panel.armed
    local power=armed and 1 or .55
    -- Instruments, keypad, clock, overhead switches and passenger gauges.
    light(-.404,.307,.61,90,183,255,.22,1.15)
    light(-.128,.344,.734,255,183,93,.105,1.6)
    light(-.09,.172,.49,255,147,53,.137,.74)
    light(0,-.267,.89,121,255,154,.16,.25)
    light(.36,.407,.67,255,200,117,.207,1.35)
    light(-.026,.282,.65,255,30,5,.13,.28*power)
    light(-.026,.263,.61,17,255,80,.13,.22*power)
    light(-.026,.244,.57,255,144,6,.13,.25*power)
    -- Three branches of the flux capacitor pulse toward the center.
    local f=(t*(armed and 3.5 or 1.3))%1
    for _,p in {{-.075,.067},{.075,.067},{0,-.09}} do
        light(-.005+p[1]*(1-f),-.803,.72+p[2]*(1-f),107,203,255,.115,power*8)
    end
    local x,y,z=call("CAMERA::GET_FINAL_RENDERED_CAM_COORD","->v3")
    local a,b,c=call("ENTITY::GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS","h,v3->v3",car,x,y,z)
    if not panel or math.abs(a)>.77 or b<-.85 or b>.48 or c<.44 or c>1.16 then return end
    if b>-.68 then capacitor(f,armed) end
    if b>.2 then return end
    local mph=math.floor(call("ENTITY::GET_ENTITY_SPEED","h->f32",car)*2.236936+.5)
    field(string.format("%03d",math.min(mph,999)),-.274,.365,.726,.065,.025,red,0)
    row(panel.destination,0,red)
    row(panel.present,1,green)
    row(panel.departed,2,amber)
end
local failed=false
vise.on_tick(function(dt)
    if failed then return end
    local ok,err=pcall(tick,dt)
    if not ok then
        failed=true
        table.clear(lines)
        vise.log("[DMC cabin] "..tostring(err))
        pcall(clear)
    end
end)
