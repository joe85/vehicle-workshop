-- DMC-12 pilot for the isolated VISE 1.0.2.1 runner.
local call, input = vise.native.call, vise.input
local model = vise.mm3_64("dmc12_gta5")
local car, visible, entry
local mode, altitude, yaw, speed, climb, turn, bank, pitch = "ROAD", 0, 0, 0, 0, 0, 0, 0
local boost, doors, circuits, flash, charge = false, false, false, 0, false
local mph, height, status, notice = 0, 0, "", 0
local liftInput=0
local firstTick=true
local upSince,downSince
local menuOpen=false
vise.events.on("dmc:menu",function(open)
    menuOpen=open
    upSince,downSince=nil,nil
end)
local holdSeconds,tapSeconds=.65,.45
local phoneAction=vise.joaat("INPUT_PHONE")
local hudAction=vise.joaat("INPUT_HUD_SPECIAL")
local gearTimer
local deployHeight = 2.25
-- Metres per second. Normal throttle must be able to cross 88 mph.
local cruiseSpeed,boostSpeed=49.2,61
local function log(s) vise.log("[DMC] " .. s) end
local function message(s)
    log(s)
    status, notice = s, 3
end
local function play(name)
    if not vise.audio then return end
    local ok, result, why = pcall(vise.audio.play, "dmc/" .. name .. ".wav")
    if not ok or result == false then log("Sound " .. name .. " " .. tostring(why or result)) end
end
local function valid(v)
    return v and vise.native.handle_valid(v) and call("ENTITY::DOES_ENTITY_EXIST","h->b",v)
end
local function playerCar()
    local ped = call("PLAYER::GET_PLAYER_PED","i32->h",0)
    if not valid(ped) or not call("PED::IS_PED_IN_ANY_VEHICLE","h,b->b",ped,false) then return end
    local v = call("PED::GET_VEHICLE_PED_IS_USING","h,b->h",ped,false)
    if valid(v) and call("ENTITY::GET_ENTITY_MODEL","h->u64",v)==model
        and call("VEHICLE::GET_PED_IN_VEHICLE_SEAT","h,i32->h",v,-1)==ped then return v end
end
local function approach(a,b,f) return a+(b-a)*math.min(f,1) end
local function position() return call("ENTITY::GET_ENTITY_COORDS","h,b->v3",car,true) end
local function clear()
    entry=nil
    upSince,downSince=nil,nil
    -- Gravity and collision remain enabled. Stopping ticks hands motion back to the game.
    mode, car, visible, boost, doors, circuits, charge, flash = "ROAD", nil, false, false, false, false, false, 0
end
local function toggle()
    gearTimer=nil
    if mode=="HOVER" then
        mode, boost = "LANDING", false
        message("Landing")
        return
    end
    local _,_,z=position()
    local vx,vy,vz=call("ENTITY::GET_ENTITY_VELOCITY","h,i32->v3",car,0)
    pitch,bank,yaw=call("ENTITY::GET_ENTITY_ROTATION","h,i32->v3",car,2)
    altitude = z+math.max(0,3-height)
    speed,climb,turn = -math.sin(yaw)*vx+math.cos(yaw)*vy,math.clamp(vz,-3,3),0
    mode="HOVER"
    play("toHover")
    message("Hover engaged")
end
local function light(x,y,z,r,g,b,radius,power)
    local a,c,d=call("ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS","h,v3->v3",car,x,y,z)
    call("GRAPHICS::DRAW_LIGHT_WITH_RANGE","v3,i32,i32,i32,f32,f32->",a,c,d,r,g,b,radius,power)
end
local function fly(dt,throttle,steer,lift,turbo)
    local _,_,z=position()
    if mode=="LANDING" then
        -- Keep the rims down-facing until the flare. Latch once so uneven
        -- ground cannot make the gear fold back up mid-deployment.
        if not gearTimer and height>=0 and height<=deployHeight then
            gearTimer=0
            play("toRegular")
            log(string.format("Gear down requested at %.2f m",height))
        end
        if gearTimer then gearTimer+=dt end
        if gearTimer and gearTimer>=.95 and height>=0 and height<0.48 then
            mode="ROAD"
            message("Road mode")
            return
        end
        throttle,steer,turbo=0,0,false
        altitude=z-math.clamp(height*0.4,0.4,4)
    else
        altitude=math.clamp(altitude+lift*dt*10,z-6,z+6)
        if height>=0 and height<1 then altitude=math.max(altitude,z+1-height) end
    end
    if turbo and not boost then play("boost") end
    boost=turbo
    -- Respect forward speed lost to a collision before applying thrust again.
    -- Ignore sideways deflection and impulses that would add propulsion.
    if speed~=0 and call("ENTITY::HAS_ENTITY_COLLIDED_WITH_ANYTHING","h->b",car) then
        local vx,vy=call("ENTITY::GET_ENTITY_VELOCITY","h,i32->v3",car,0)
        local forward=-math.sin(yaw)*vx+math.cos(yaw)*vy
        speed=math.clamp(forward,math.min(speed,0),math.max(speed,0))
    end
    local target=throttle*(throttle<0 and 14 or (turbo and boostSpeed or cruiseSpeed))
    speed+=math.clamp(target-speed,-dt*22,dt*(turbo and 25 or 13))
    turn=approach(turn,steer*1.15,dt*4)
    yaw=(yaw+turn*dt)%(2*math.pi)
    climb=approach(climb,math.clamp((altitude-z)*2.5,-10,10),dt*5)
    if height>=0 then
        local limit=math.max(1.55,1.25*(height-1.8))
        if mode=="HOVER" then limit=math.min(limit,math.max(0,(height-1)*2)) end
        -- Allow time for the plugin's heartbeat timeout and full animation
        -- even if the driver begins landing from a very low hover.
        if gearTimer and gearTimer<.95 then limit=math.min(limit,math.max(0,(height-.6)/(.95-gearTimer))) end
        climb=math.max(climb,-limit)
    end
    pitch=approach(pitch,climb*0.017,dt*4)
    bank=approach(bank,-turn*math.min(0.30,math.abs(speed)*0.016),dt*5)
    call("ENTITY::SET_ENTITY_ANGULAR_VELOCITY","h,v3->",car,0,0,0)
    call("ENTITY::SET_ENTITY_ROTATION","h,v3,i32,b->",car,pitch,bank,yaw,2,true)
    call("ENTITY::SET_ENTITY_VELOCITY","h,v3->",car,-math.sin(yaw)*speed,math.cos(yaw)*speed,climb+4.9*dt)
    if boost then light(0,-2,0.2,50,155,255,6,4) end
end
local function axis(a,b)
    return (input.is_down(a) and 1 or 0)-(input.is_down(b) and 1 or 0)
end
local function dead(v) return math.abs(v)>0.16 and v or 0 end
local function readLift()
    local keys=axis("PAGEUP","PAGEDOWN")
    if keys~=0 then return keys end
    -- VISE reports positive Y toward the top of the pad. Pull back to climb.
    return -input.pad_axis("LY")
end
local function circuitButtons()
    -- Reserve the phone and HUD shortcuts only while driving this car.
    for _,group in {0,2} do
        call("PAD::DISABLE_CONTROL_ACTION","i32,u32,b->",group,phoneAction,true)
        call("PAD::DISABLE_CONTROL_ACTION","i32,u32,b->",group,hudAction,true)
    end
    local up,down=input.pad_is_down("DPAD_UP"),input.pad_is_down("DPAD_DOWN")
    if menuOpen or entry or (up and down) or not input.pad_connected() then
        upSince,downSince=nil,nil
        return false,false
    end
    local now=vise.perf.now_ms()/1000
    if input.pad_just_pressed("DPAD_UP") then upSince=now end
    if input.pad_just_pressed("DPAD_DOWN") then downSince=now end
    local arm=up and upSince~=nil and now-upSince>=holdSeconds
    local advance=not down and downSince~=nil and now-downSince<=tapSeconds
    if not up or arm then upSince=nil end
    if not down then downSince=nil end
    return arm,advance
end
local function readClock()
    local function get(field) return call("CLOCK::GET_CLOCK_"..field,"->i32") end
    return {get("DAY_OF_MONTH"),get("MONTH")+1,get("YEAR"),get("HOURS"),get("MINUTES")}
end
local months={"JAN","FEB","MAR","APR","MAY","JUN","JUL","AUG","SEP","OCT","NOV","DEC"}
local function stamp(t)
    if not t then return "--- -- ----   --:--" end
    return string.format("%s %02d %04d   %02d:%02d",months[t[2]] or "---",t[1],t[3],t[4],t[5])
end
local destinations={{21,10,2015,16,29},{26,10,1985,1,21}}
local index, present, departed, target, origin, delay, refresh=1,nil,nil,nil,nil,0,0
local panelTimer=0
local function parseDestination(s)
    if not s:match("^%d+$") or #s~=12 then return end
    local m,d,y,h,n=tonumber(s:sub(1,2)),tonumber(s:sub(3,4)),tonumber(s:sub(5,8)),tonumber(s:sub(9,10)),tonumber(s:sub(11,12))
    local leap=y%400==0 or (y%4==0 and y%100~=0)
    local days={31,leap and 29 or 28,31,30,31,30,31,31,30,31,30,31}
    if y<1970 or y>2037 or not days[m] or d<1 or d>days[m] or h>23 or n>59 then return end
    return {d,m,y,h,n}
end
local function keypad()
    if input.just_pressed("N") then
        entry=if entry then nil else ""
        circuits=false
        play("beep")
    end
    if not entry then return false end
    for digit=0,9 do
        if #entry<12 and (input.just_pressed("NUMPAD"..digit) or input.just_pressed(tostring(digit))) then
            entry..=tostring(digit)
            play(tostring(digit))
        end
    end
    if input.just_pressed("BACKSPACE") then entry=entry:sub(1,-2) end
    if input.just_pressed("ENTER") then
        local custom=parseDestination(entry)
        if custom then
            destinations[4],index=custom,4
            message("Destination  "..stamp(custom))
            play("tfcEnter")
        else
            message("Invalid date  /  1970 - 2037")
            play("tfcError")
        end
        entry=nil
    end
    return true
end
local function setClock(t)
    call("CLOCK::SET_CLOCK_DATE","i32,i32,i32->",t[1],t[2]-1,t[3])
    call("CLOCK::SET_CLOCK_TIME","i32,i32,i32,b->",t[4],t[5],0,true)
end
local function timeTick(dt,arm,selectNext)
    refresh-=dt
    flash=math.max(0,flash-dt)
    if refresh<=0 then
        present=readClock()
        destinations[3]=destinations[3] or present
        refresh=.25
    end
    local padArm,padNext=circuitButtons()
    if target then
        delay-=dt
        if delay<=0 then
            present=readClock()
            if present[1]==target[1] and present[2]==target[2] and present[3]==target[3]
                and present[4]==target[4] and math.abs(present[5]-target[5])<=1 then
                departed=origin
                destinations[3]=origin
                index=3
                message("Arrived  "..stamp(present))
                play("reentry")
            else
                setClock(origin)
                message("Destination rejected")
                play("tfcError")
            end
            target=nil
        end
        return
    end
    if not menuOpen and keypad() then return end
    if selectNext or padNext then
        index=index%#destinations+1
        play("tfcEnter")
        message("Destination  "..stamp(destinations[index]))
    end
    if arm or padArm then
        circuits=not circuits
        play(circuits and "tfcOn" or "tfcOff")
        message(circuits and "Armed  /  Reach 88 MPH" or "Circuits off")
    end
    if flash>0 then light(0,0,1,140,210,255,12,flash*55) end
    if not circuits or mph<55 then charge=false; return end
    local vx,vy=call("ENTITY::GET_ENTITY_VELOCITY","h,i32->v3",car,0)
    local heading=call("ENTITY::GET_ENTITY_HEADING","h->f32",car)
    local forward=(-math.sin(heading)*vx+math.cos(heading)*vy)*2.236936
    if forward>=55 then vise.events.emit("dmc:charge",forward) end
    if forward<75 then charge=false; return end
    if not charge then charge=true; play("sparks") end
    if forward>=88 then
        origin,target=readClock(),destinations[index]
        log(string.format("Jump %.1f MPH  %s -> %s",forward,stamp(origin),stamp(target)))
        setClock(target)
        vise.events.emit("dmc:jump",true)
        flash,delay,circuits,charge=.5,.2,false,false
        play("instant")
    end
end
local function tick(dt)
    if not vise.native.available() then return end
    local v=playerCar()
    local resume=firstTick and v~=nil
    firstTick=false
    if v~=car then
        clear()
        if v then car=v; message("DMC-12 online") end
    end
    if not car then return end
    visible=true
    dt=math.clamp(dt,0.001,0.075)
    notice=math.max(notice-dt,0)
    height=call("ENTITY::GET_ENTITY_HEIGHT_ABOVE_GROUND","h,b->f32",car,true)
    mph=call("ENTITY::GET_ENTITY_SPEED","h->f32",car)*2.236936
    -- A live reload loses the old VM's mode. Reacquire an airborne driver
    -- only on startup, never when entering a car during ordinary play.
    if resume and height>.75 then toggle() end
    local toggleHover=not menuOpen and (input.just_pressed("H") or input.pad_just_pressed("L3"))
    local throttle=math.clamp(axis("W","S")+input.pad_axis("RT")-input.pad_axis("LT"),-1,1)
    local steer=math.clamp(axis("A","D")-dead(input.pad_axis("LX")),-1,1)
    local lift=readLift()
    liftInput=lift
    local turbo=not menuOpen and (input.is_down("SHIFT") or input.pad_is_down("RB"))
    local doorKey=not menuOpen and input.just_pressed("J")
    local armKey,selectNext=not menuOpen and input.just_pressed("T"),not menuOpen and input.just_pressed("Y")
    if toggleHover then toggle() end
    if mode=="LANDING" and not toggleHover and lift>.55 then toggle() end
    if (doorKey and mph<2) or (doors and mph>=2) then
        doors=not doors
        for _,i in {0,2} do
            if call("VEHICLE::_DOES_VEHICLE_HAVE_DOOR","h,i32->b",car,i) then
                if doors then call("VEHICLE::SET_VEHICLE_DOOR_OPEN","h,i32,b,b->",car,i,false,true)
                else call("VEHICLE::SET_VEHICLE_DOOR_SHUT","h,i32,b->",car,i,true) end
            end
        end
        play(doors and "doorOpen" or "doorClose")
    end
    if doors then
        for _,i in {0,2} do
            call("VEHICLE::SET_VEHICLE_DOOR_CONTROL","h,i32,i32,f32->",car,i,1,1)
        end
    end
    if mode~="ROAD" then fly(dt,throttle,steer,lift,turbo) end
    if (mode=="HOVER" and height>0.65) or (mode=="LANDING" and not gearTimer) then
        vise.events.emit("dmc:flight",true)
    end
    timeTick(dt,armKey,selectNext)
    panelTimer-=dt
    if panelTimer<=0 then
        panelTimer=.1
        vise.events.emit("dmc:panel",{
            destination=stamp(destinations[index]), present=stamp(present),
            departed=stamp(departed), armed=circuits, doors=doors
        })
    end
end
local failed=false
vise.on_tick(function(dt)
    if failed then return end
    local ok,err=pcall(tick,dt)
    if not ok then clear(); failed=true; log("Stopped: "..tostring(err)) end
end)
vise.ui.on_hud(function()
    if not visible or menuOpen then return end
    local ui=vise.ui
    if flash>0 then ui.draw_rect(0,0,8192,8192,0.75,0.92,1,flash*1.25) end
    ui.draw_rect(34,144,330,148,0.025,0.038,0.055,0.91,6)
    ui.draw_rect(34,144,4,148,0.2,0.91,0.96,1)
    ui.draw_text(48,151,"DMC-12    /    "..mode..(boost and "   BOOST" or ""),0.4,0.95,1,1)
    ui.draw_text(48,172,string.format("%03d MPH    %05.1f M AGL",math.floor(mph+0.5),height),1,0.72,0.28,1)
    if math.abs(liftInput)>.01 then
        local direction=liftInput>0 and "CLIMB" or "DESCEND"
        ui.draw_text(230,172,string.format("%s %d%%",direction,math.floor(math.abs(liftInput)*100+.5)),.4,.95,1,1)
    end
    ui.draw_text(48,196,"DESTINATION",1,.33,.26,1)
    ui.draw_text(171,196,stamp(destinations[index]),1,.33,.26,1)
    ui.draw_text(48,217,"PRESENT",.25,1,.54,1)
    ui.draw_text(171,217,stamp(present),.25,1,.54,1)
    ui.draw_text(48,238,"DEPARTED",1,.67,.2,1)
    ui.draw_text(171,238,stamp(departed),1,.67,.2,1)
    local help=circuits and "ARMED   /   88 MPH   /   Hold UP or T to cancel" or "Hold UP  Arm    Tap DOWN  Date    N  Set"
    if upSince then help=circuits and "Hold UP to cancel time circuits" or "Hold UP to arm time circuits" end
    local hint=entry and ("MMDDYYYYhhmm    "..entry.."_") or (notice>0 and status or help)
    ui.draw_text(48,265,hint,0.86,0.9,0.96,1)
end)
log("Loaded")
