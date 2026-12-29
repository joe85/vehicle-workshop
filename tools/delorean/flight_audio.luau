-- Keep sound separate from the flight controller so reloading it in mid-air
-- never changes the vehicle physics. The wheel signal lasts through descent.
local audio = vise.audio
local call = vise.native.call
local model = vise.mm3_64("dmc12_gta5")
local layers = {
    {file="lift", volume=.52, period=14.3},
    {file="thrust", volume=.76, period=14.8},
}
local lease, level, power = 0, 0, 0
local active, warned = false, false

vise.events.on("dmc:flight", function()
    lease=.22
end)

-- These are centred cockpit sounds. VISE uses inverse-distance gain, so
-- moving along the forward axis gives continuous volume without panning.
local function gain(id, amount)
    audio.move(id,0,1/math.max(.005,amount),0)
end

local function stop(layer)
    if layer.current then audio.stop(layer.current) end
    if layer.previous then audio.stop(layer.previous) end
    layer.current,layer.previous,layer.started=nil,nil,nil
end

local function mix(layer, amount, now)
    if layer.current and not audio.playing(layer.current) then stop(layer) end
    if not layer.current or now-layer.started>=layer.period then
        -- Each WAV lasts 16s. Crossfade before it ends, using wall time.
        if layer.retry and now<layer.retry then return end
        local id=audio.play_at("dmc/"..layer.file..".wav",0,200,0,
            {near=1,far=200,volume=layer.volume})
        if not id then
            if not warned then vise.log("[DMC] Flight sound unavailable: "..layer.file); warned=true end
            layer.retry=now+2
            return
        end
        if layer.previous then audio.stop(layer.previous) end
        layer.previous,layer.current,layer.started=layer.current,id,now
    end
    if layer.previous then
        local t=math.clamp((now-layer.started)/.9,0,1)
        gain(layer.previous,amount*math.cos(t*math.pi/2))
        amount*=math.sin(t*math.pi/2)
        if t>=1 then audio.stop(layer.previous);layer.previous=nil end
    end
    gain(layer.current,amount)
end

local function thrust()
    local ped=call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not vise.native.handle_valid(ped) then return 0 end
    local car=call("PED::GET_VEHICLE_PED_IS_USING","h,b->h",ped,false)
    if not vise.native.handle_valid(car) or not call("ENTITY::DOES_ENTITY_EXIST","h->b",car)
        or call("ENTITY::GET_ENTITY_MODEL","h->u64",car)~=model then return 0 end
    local x,y,z=call("ENTITY::GET_ENTITY_VELOCITY","h,i32->v3",car,0)
    local cruise=math.sqrt(x*x+y*y)/61
    return math.clamp(cruise+.5*math.max(z,0)/10,0,1)
end

vise.on_tick(function(dt)
    if not active and lease<=0 then return end
    if not active then
        audio.listener(0,0,0,0)
        active=true
    end
    lease=math.max(lease-dt,0)
    local flying=lease>0 and vise.native.available()
    level=math.clamp(level+(flying and 1.5 or -2.8)*dt,0,1)
    if level==0 then
        for _,layer in layers do stop(layer) end
        power,active=0,false
        return
    end
    power+=((flying and thrust() or 0)-power)*math.min(1,dt*5)
    local now=vise.perf.now_ms()/1000
    mix(layers[1],level*(1-.34*power),now)
    mix(layers[2],level*power,now)
end)
