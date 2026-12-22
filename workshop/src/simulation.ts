// A repeatable comparison model in SI units.
// Use the donor's top gear to estimate a fixed final drive at 7,000 rpm.
export type Setup = Record<string, number>
export type Point = {time:number; distance:number; speed:number; gear:number; rpm:number}
export type Transmission = {ratios:number[]; maxSpeed:number; finalDrive:number}

export function ratioSettings(ratios:number[]):Setup {
  const settings:Setup={gearCount:ratios.length-1}
  ratios.forEach((ratio,i)=>settings["gearRatio."+i]=ratio)
  return settings
}

export function stockGears(box:Transmission):Setup {
  const ratios=box.ratios.map(r=>Number(r.toFixed(5)))
  return {...ratioSettings(ratios),gearSpeedScale:box.maxSpeed*ratios[ratios.length-1]}
}

export function gearSpeeds(s:Setup){
  return Array.from({length:s.gearCount},(_,i)=>s.gearSpeedScale/s["gearRatio."+(i+1)])
}
const gravity=9.81, redline=7000*Math.PI/30, step=0.025
const clamp=(v:number,lo:number,hi:number)=>Math.max(lo,Math.min(hi,v))
const shiftDelay=0.24
const quarterMile=402.336 // meters

function dynamics(s:Setup){
  const gears=gearSpeeds(s)
  const mass=s.fMass, bias=s.fDriveBiasFront
  const drag=(v:number)=>0.012*gravity + 0.5*1.225*0.7*(s.fInitialDragCoeff/7)*v*v/mass
  const rpm=(v:number,g:number)=>clamp(v/gears[g],0.24,1)
  // Approximate axle load and longitudinal weight transfer for a 2.65 m wheelbase.
  const front=clamp(0.52+s["vecCentreOfMassOffset.y"]/2.65,0.15,0.85)
  const height=clamp(0.52+s["vecCentreOfMassOffset.z"]+s.fSuspensionRaise,0.1,1.4)
  const grip=1.08*gravity
  const limit=(v:number)=>{
    const mu=grip/(1+s.fLowSpeedTractionLossMult*0.13*Math.max(0,1-v/14))
    const transfer=mu*height/(gravity*2.65)
    return Math.min(mu,mu*front/(bias+transfer),mu*(1-front)/Math.max(0.001,1-bias-transfer))
  }
  // Total ratio divided by wheel radius is engine angular speed / road speed.
  function wheel(v:number,g:number){
    const ratio=redline/gears[g]
    const torque=s.fEngineTorqueMultiplier*(1-1.28*(rpm(v,g)-0.69)**2)
    return torque*0.87*ratio/mass
  }
  const accel=(v:number,g:number)=>(Math.min(wheel(v,g),limit(v))-drag(v))/(1+s.fEngineInertia*(redline/gears[g])**2/mass)
  const shift=(v:number,g:number)=>g+1<gears.length&&v>=gears[g]&&accel(v,g+1)>0
  const brake=gravity*Math.min(1.08,s.fBrakeForce*1.5)*(1-0.6*Math.abs(s.fBrakeBiasFront-front-0.1))
  return {gears,drag,rpm,wheel,accel,shift,brake,grip}
}

// A flying lap on a 2 km rounded square. Integrate forward for acceleration,
// then backward for braking, with a lateral grip limit on the four corners.
function lap(d:ReturnType<typeof dynamics>,top:number){
  if(top<=0||d.brake<=0)return null
  const corner=Math.min(top,Math.sqrt(d.grip*250/Math.PI))
  const v=[corner]
  for(let x=1;x<=375;x++){
    const prev=v[x-1]
    const g=d.gears.findIndex(max=>prev<max)
    const a=g<0?0:Math.max(0,d.accel(prev,g))
    v.push(Math.min(top,Math.sqrt(prev*prev+2*a)))
  }
  v[375]=corner
  let time=125/corner
  for(let x=374;x>=0;x--){
    v[x]=Math.min(v[x],Math.sqrt(v[x+1]**2+2*(d.brake+d.drag(v[x+1]))))
    time+=2/(v[x]+v[x+1])
  }
  return time*4
}

function between(a:Point,b:Point,f:number):Point{
  const lerp=(x:number,y:number)=>x+(y-x)*f
  return {time:lerp(a.time,b.time),distance:lerp(a.distance,b.distance),speed:lerp(a.speed,b.speed),
    gear:f<1?a.gear:b.gear,rpm:lerp(a.rpm,b.rpm)}
}
export function atTime(points:Point[],time:number){
  const i=Math.min(points.length-1,Math.max(0,Math.floor(time/step)))
  const a=points[i], b=points[i+1]
  return b?between(a,b,clamp((time-a.time)/(b.time-a.time),0,1)):a
}

export function simulate(setup:Setup){
  const d=dynamics(setup), gears=d.gears
  let top=0,topGear=0
  // Find the first equilibrium reachable from rest, including a gearing limit.
  for(let g=0;g<gears.length;g++){
    if(d.accel(top,g)<=0)break
    topGear=g
    let hi=gears[g]
    if(d.accel(hi,g)>=0){top=hi;continue}
    for(let i=0;i<28;i++){
      const mid=(top+hi)/2
      if(d.accel(mid,g)>0)top=mid
      else hi=mid
    }
    break
  }
  let speed=0,distance=0,gear=0,shifting=0
  let sprint:Point|undefined,quarter:Point|undefined
  const points:Point[]=[{time:0,distance,speed,gear,rpm:0}]
  const shifts:Point[]=[]
  for(let i=1;i<=120/step&&top>0;i++){
    const prev=points[i-1]
    if(!shifting&&d.shift(speed,gear)){
      gear++
      shifting=shiftDelay
      shifts.push(prev)
    }
    const a=shifting?-d.drag(speed):d.accel(speed,gear)
    shifting=Math.max(0,shifting-step)
    speed=clamp(speed+step*a,0,Math.min(top,gears[gear]))
    distance+=(speed+prev.speed)*0.5*step
    const p={time:i*step,distance,speed,gear,rpm:d.rpm(speed,gear)}
    if(!sprint&&speed>=100/3.6)sprint=between(prev,p,(100/3.6-prev.speed)/(speed-prev.speed))
    if(!quarter&&distance>=quarterMile)quarter=between(prev,p,(quarterMile-prev.distance)/(distance-prev.distance))
    if(distance>=1000){
      points.push(between(prev,p,(1000-prev.distance)/(distance-prev.distance)))
      break
    }
    points.push(p)
  }
  const end=points[points.length-1]
  const finish=end.distance>=999.999?end.time:null
  return {gears,points,shifts,top,topGear,sprint,quarter,finish,end,lap:lap(d,top),wheel:d.wheel,drag:d.drag}
}
export type Run=ReturnType<typeof simulate>

// The drag strip ends before the full-throttle run. Hold each finisher at the line.
export function raceProgress(run:Run,time:number){
  if(run.quarter && time>=run.quarter.time)return 1
  return atTime(run.points,time).distance/quarterMile
}
