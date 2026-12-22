import { atTime, gearSpeeds, raceProgress, ratioSettings, simulate, stockGears } from "../src/simulation"

function check(test:boolean,description:string) {
  if (!test) throw new Error(description)
}
// Existing reference drive cycle, expressed as a six-speed test gearbox.
const gears=[65,103,146,194,249,322].map(v=>v/3.6)
const car={
  ...ratioSettings([-3,...gears.map(v=>60/v)]),gearSpeedScale:60,
  fMass:1550, fEngineTorqueMultiplier:300, fEngineInertia:0.16, fDriveBiasFront:0.4,
  fInitialDragCoeff:8, fBrakeForce:0.8, fBrakeBiasFront:0.57, fLowSpeedTractionLossMult:0.5,
  fSuspensionRaise:0, "vecCentreOfMassOffset.y":0, "vecCentreOfMassOffset.z":0
}
const run=simulate(car)
check(run.finish!==null && Math.abs(run.end.distance-1000)<1e-6,"Run ends at 1 km")
check(run.quarter?.distance===402.336 && run.quarter.time<run.end.time,"Quarter-mile interpolation")
check(raceProgress(run,0)===0 && raceProgress(run,run.quarter!.time)===1,"Drag race finishes at the quarter-mile time")
check(Math.abs(raceProgress(run,5)-atTime(run.points,5).distance/402.336)<1e-9,"Race position uses the quarter-mile distance")
check(!!run.sprint && Math.abs(run.sprint.speed*3.6-100)<1e-6,"Sprint interpolation")
check(run.top<gears.at(-1)! && Math.abs(run.wheel(run.top,run.topGear)-run.drag(run.top))<0.0001,"Force balance")
check(atTime(run.points,0).distance===0 && atTime(run.points,130)===run.end,"Replay bounds")
check(run.points.every((p,i)=>p.gear<gears.length && p.rpm<=1 && p.speed<=run.top &&
  (!i || p.distance>=run.points[i-1].distance)),"Replay progresses through reachable gears")
check(simulate({...car,fEngineTorqueMultiplier:510}).top>run.top,"More torque improves a drag-limited top speed")
check(simulate({...car,fInitialDragCoeff:14}).top<run.top,"More resistance reduces top speed")
check(simulate({...car,fBrakeForce:0.2}).lap!>run.lap!,"Braking affects lap times")
check(simulate({...car,fBrakeForce:0}).lap===null,"No brake lap unavailable")
const stalled=simulate({...car,fMass:200000,fEngineTorqueMultiplier:1})
check(!stalled.sprint && !stalled.quarter && !stalled.finish && stalled.top===0,"No invented times for an unreachable distance")
const limited=simulate({...car,fEngineTorqueMultiplier:340})
check(limited.top===gears[4] && limited.wheel(limited.top,5)<limited.drag(limited.top),"Stops at fifth gear when sixth lacks torque")
const fast=simulate({...car,fInitialDragCoeff:0,fEngineTorqueMultiplier:3000})
check(fast.top===gears.at(-1),"Gearing limits speed")
check(raceProgress(fast,run.quarter!.time)===1 && raceProgress(run,fast.quarter!.time)<1,"First car waits at the finish")
check(raceProgress(stalled,120)===0,"Stalled car stays at the start")
const stock=stockGears({ratios:[-3.38,3.38,2,1.32,1,0.77],maxSpeed:67.2,finalDrive:-1})
const five=simulate({...car,...stock})
check(five.gears.length===5 && Math.abs(five.gears[4]-67.2)<1e-5,"Uses the donor's gear count and speed")
const shorter={...stock,"gearRatio.1":4}
check(gearSpeeds(shorter)[0]<five.gears[0] && gearSpeeds(shorter)[1]===five.gears[1],"Shortening first only changes its redline speed")
check(simulate({...car,...shorter}).quarter?.time!==five.quarter?.time,"Ratio edits change quarter-mile results")
check(simulate({...car,...stock,"gearRatio.0":-4}).quarter?.time===five.quarter?.time,"Reverse has no effect on a forward run")
const single=simulate({...car,...stock,gearCount:1})
check(single.shifts.length===0 && single.top===five.gears[0],"Single-speed runs stop at first gear redline")
check(five.gears.length===5 && five.shifts.every(p=>p.gear<4),"Comparison runs have independent gear counts")
console.log("Simulation checks passed")
