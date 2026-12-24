import { useEffect, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ChevronRight, LoaderCircle, RotateCcw, SlidersHorizontal, Palette } from "lucide-react"
import { Performance } from "./Performance"
import { stockGears, type Transmission } from "./simulation"
import { TransmissionEditor, savedRatios, transmissionEdits } from "./Transmission"
import {usePlateEditor} from "./Customize"
import {renderPlate,original as defaultLayout,type PlateChange} from "./plate"
import "./tuning.css"

export type Tune = Record<string,number>
type Field = {key:string; min:number; max:number; source:number|null; donor:number[]}
type Profile = {transmission:Transmission; donor:string; handling:string|null; skipped:string[]; fields:Field[]; overrides:Tune}
export type Changes={tune?:Tune,plate?:PlateChange,restorePlates?:true}
type Props = {name:string; visible:boolean; installed:boolean; busy:boolean; stage:string; opponents:{name:string;title:string}[]; queued?:Changes; apply:(changes:Changes)=>void}

const groups = ["Powertrain","Transmission","Grip","Brakes","Body"] as const
// Slider ranges favor ordinary cars. The number input accepts the full converter range.
const labels:Record<string,[typeof groups[number],string,string,number,number?]> = {
  fDriveBiasFront:["Powertrain","Front drive bias","Share of drive torque sent to the front wheels. Use 0 for rear drive or 1 for front drive.",.01],
  fEngineTorqueMultiplier:["Powertrain","Engine torque","Scales the donor’s torque curve. Higher values give more pull and can overwhelm grip.",1,1200],
  fEngineInertia:["Powertrain","Engine inertia","Higher inertia makes the engine slower to gain and lose revs.",.005,1],
  fInitialDragCoeff:["Powertrain","Air resistance","More drag limits acceleration at higher speeds.",.1,25],
  fSteeringLock:["Grip","Steering lock (°)","Maximum steering angle. Higher angles allow tighter turns.",.5],
  fTractionBiasFront:["Grip","Front traction bias","Shifts the grip balance toward the front as the value rises.",.005],
  fLowSpeedTractionLossMult:["Grip","Low-speed grip loss","Increase for easier wheelspin when pulling away.",.05,4],
  fBrakeForce:["Brakes","Brake force","Higher force slows the car harder until the tires lose grip.",.01,3],
  fBrakeBiasFront:["Brakes","Front brake bias","Fraction of braking applied at the front. An even split is 0.5.",.005],
  fHandBrakeForce:["Brakes","Handbrake force","Controls how strongly the handbrake slows the wheels.",.01,3],
  fMass:["Body","Mass (kg)","Changes vehicle weight and momentum during collisions.",1,5000],
  "vecCentreOfMassOffset.x":["Body","Center of mass · lateral (m)","Moves weight across the car. Positive is right.",.005],
  "vecCentreOfMassOffset.y":["Body","Center of mass · longitudinal (m)","Positive values move weight toward the front axle.",.005],
  "vecCentreOfMassOffset.z":["Body","Center of mass · height (m)","Lower values reduce the tendency to tip.",.005],
  "vecInertiaMultiplier.x":["Body","Pitch inertia","Resistance to pitching under braking and acceleration.",.01,4],
  "vecInertiaMultiplier.y":["Body","Roll inertia","Resistance to rotating around the length of the car.",.01,4],
  "vecInertiaMultiplier.z":["Body","Yaw inertia","Higher values slow the car’s rotation into turns.",.01,4],
  fOilVolume:["Body","Oil volume (L)","Amount of engine oil in the vehicle.",.1,20],
}
const fmt=(n:number)=>String(Number(n.toFixed(5)))
const initial=(f:Field)=>f.source??Number(fmt(f.donor[0]))
const baseline=(f:Field)=>f.source!==null?String(f.source):[...new Set(f.donor.map(fmt))].join(" / ")

function original(p:Profile):Tune{
  return {...stockGears(p.transmission),...Object.fromEntries(p.fields.map(f=>[f.key,initial(f)]))}
}

export function TuneCar({name,visible,opponents,installed,busy,stage,queued,apply}:Props){
  const [design,setDesign]=useState(false)
  const plate=usePlateEditor(name,busy,queued?.restorePlates?null:queued?.plate)
  const [texture,setTexture]=useState<PlateChange>()
  const [renderError,setRenderError]=useState("")
  const [against,setAgainst]=useState("original")
  const [opponent,setOpponent]=useState<Tune>()
  const [comparisonError,setComparisonError]=useState("")
  useEffect(()=>{
    if(against==="original"||against==="saved"||against==="donor")return
    let active=true
    invoke<Profile>("car_tuning",{name:against}).then(p=>{
      if(active)setOpponent({...original(p),...p.overrides})
    }).catch(e=>{if(active)setComparisonError(String(e))})
    return ()=>{active=false}
  },[against])
  const [profile,setProfile]=useState<Profile>()
  const [error,setError]=useState("")
  const [group,setGroup]=useState<string>(groups[0])
  const [draft,setDraft]=useState<Record<string,string>>({})
  const [ratioDraft,setRatioDraft]=useState<string[]>()
  const [review,setReview]=useState(!!queued)
  useEffect(()=>{
    setTexture(undefined)
    setRenderError("")
    if(!review||!plate.change)return
    let live=true
    renderPlate(plate.change).then(result=>{if(live)setTexture(result)})
      .catch(e=>{if(live)setRenderError(String(e))})
    return ()=>{live=false}
  },[review,plate.change])
  useEffect(()=>{
    let active=true
    invoke<Profile>("car_tuning",{name}).then(p=>{
      if(!active)return
      const values=queued?.tune??p.overrides
      setRatioDraft(savedRatios(p.transmission,values))
      setDraft(Object.fromEntries(Object.entries(values).filter(([k])=>p.fields.some(f=>f.key===k)).map(([k,v])=>[k,String(v)])))
      setProfile(p)
    }).catch(e=>{if(active)setError(String(e))})
    return ()=>{active=false}
  },[name])
  const fields=profile?.fields??[]
  function value(f:Field){return draft[f.key]??String(initial(f))}
  function invalid(f:Field){
    const n=Number(value(f))
    return value(f).trim()===""||!Number.isFinite(n)||n<f.min||n>f.max
  }
  function override(f:Field){
    return draft[f.key]!==undefined && (Number(value(f))!==initial(f)||new Set(f.donor.map(fmt)).size>1&&f.source===null)
  }
  const edits:Tune={}
  for(const f of fields)if(override(f))edits[f.key]=Number(value(f))
  const changed=fields.filter(f=>invalid(f)||edits[f.key]!==profile?.overrides[f.key])
  const ratios=ratioDraft??(profile?savedRatios(profile.transmission,profile.overrides):[])
  const gearbox=profile?transmissionEdits(profile.transmission,profile.overrides,ratios):undefined
  Object.assign(edits,gearbox?.edits)
  const handlingCount=changed.length+(gearbox?.changes.length??0)
  const count=handlingCount+Number(plate.dirty)
  function submit(){
    const changes:Changes={}
    if(handlingCount)changes.tune=edits
    if(plate.change===null)changes.restorePlates=true
    else if(plate.change){
      if(!texture)return
      changes.plate=texture
    }
    apply(changes)
  }
  const bad=fields.find(invalid)
  const problem=bad?labels[bad.key][1]:gearbox?.error?"Transmission":undefined
  const bias=fields.find(f=>f.key==="fDriveBiasFront")
  const front=bias&&!invalid(bias)?Number(value(bias))*100:null
  function edit(key:string,v?:string){
    const next={...draft}
    if(v===undefined)delete next[key]
    else next[key]=v
    setDraft(next)
    setError("")
  }
  function go(to:string){setGroup(to);setDesign(false);setReview(false)}
  const base=profile?original(profile):{}
  const rival=against==="original"?base:against==="saved"?{...base,...profile?.overrides}:
    against==="donor"?{...base,...Object.fromEntries(fields.map(f=>[f.key,f.donor[0]]))}:opponent
  const layout=plate.change?.layout??defaultLayout
  return <div className="tune">
    {!review&&<div className="tuneNav tuneSections" role="group" aria-label="Tune Car sections">
      <button aria-pressed={!design} onClick={()=>setDesign(false)}><SlidersHorizontal size={18}/>Handling{!!handlingCount&&<i/>}</button>
      <button aria-pressed={design} onClick={()=>setDesign(true)}><Palette size={18}/>Design{plate.support==="missing"&&<span className="noPlate">No plate</span>}{plate.dirty&&<i/>}</button>
    </div>}
    {design&&!review?plate.editorView:<>
    {!profile&&!error&&!review&&<div className="tuneLoading"><LoaderCircle className="spin"/>Reading handling data…</div>}
    {(profile||review)&&<div className="tuneBody">
        <div className="tuneControls">
      {!review&&<div className="tuneNav">
        {groups.map(g=><button key={g} aria-pressed={group===g} onClick={()=>go(g)}>{g}
          {(g==="Transmission"?!!gearbox?.changes.length:changed.some(f=>labels[f.key][0]===g))&&<i/>}</button>)}
      </div>}
        <div className="tuneList" key={review?"review":group}>
          {review?<div className="tuneReview">
            <h3>{count} pending {count===1?"change":"changes"}</h3>
            {changed.map(f=><button key={f.key} disabled={busy} onClick={()=>go(labels[f.key][0])}>
              {labels[f.key][1]}<span>{profile?.overrides[f.key]??baseline(f)} → <b>{edits[f.key]??baseline(f)}</b></span>
            </button>)}
            {gearbox?.changes.map(c=><button key={c.label} disabled={busy} onClick={()=>go("Transmission")}>
              {c.label}<span>{c.from} → <b>{c.to}</b></span>
            </button>)}
            {plate.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setDesign(true)}}>
              License plate<span>{plate.change?<><b>{plate.change.text||"Blank"}</b> · {plate.change.name}
                <small>{layout.size}% · X {layout.x}% · Y {layout.y}%</small></>:"Restore game plates"}</span>
            </button>}
            {installed?<p className="saveRisk">Close the game first. This replaces the installed car. Back up your saves and cancel if you registered this car in-game or are unsure.</p>:
              <p>Workshop will rebuild the package for your next install. The car will stay uninstalled.</p>}
          </div>:!profile?null:group==="Transmission"?<TransmissionEditor box={profile.transmission} donor={profile.donor}
            ratios={ratios} setRatios={values=>{setRatioDraft(values);setError("")}}/>:fields.filter(f=>labels[f.key][0]===group).map(f=>{
            const [,label,help,step,limit]=labels[f.key]
            const max=Math.min(f.max,Math.max(limit??f.max,initial(f),invalid(f)?0:Number(value(f))))
            return <div key={f.key} className="tuneField">
              <div className="tuneRow">
                <label htmlFor={f.key}>{label}<small>{f.key}</small></label>
                <input type="number" id={f.key} min={f.min} max={f.max} step="any" aria-invalid={invalid(f)}
                  value={value(f)} onChange={e=>edit(f.key,e.target.value)}/>
                <button title="Reset to original" aria-label={"Reset "+label} disabled={draft[f.key]===undefined}
                  onClick={()=>edit(f.key)}><RotateCcw size={16}/></button>
              </div>
              <p>{help}</p>
              {f===bias&&front!==null&&<div className="driveSplit">
                <span>{front===100?"FWD":front===0?"RWD":"AWD"}</span>
                <span>{fmt(front)}% front · {fmt(100-front)}% rear</span>
              </div>}
              <input aria-label={label+" slider"} type="range" step={step} min={f.min} max={max}
                value={invalid(f)?initial(f):Number(value(f))} onChange={e=>edit(f.key,e.target.value)}/>
              <div className="tuneScale"><span>{f.min}</span>
                {invalid(f)?<b>Enter {f.min} to {f.max}</b>:<span>{f.source===null?"Donor":"Imported"} · {baseline(f)}{override(f)&&<b> · Tuned</b>}</span>}
                <span>{fmt(max)}</span>
              </div>
            </div>
          })}
        {profile&&<details className="tuneSummary">
          <summary>Handling source · {profile.donor}</summary>
          <p>{profile.handling?profile.handling+" · "+fields.filter(f=>f.source!==null).length+" imported values":"No matching handling.meta. Starting from the donor."}</p>
          <p>Donor · <b>{profile.donor}</b></p>
          <p>Torque and engine inertia use GTA VI settings. Suspension settings come from the donor.</p>
          {!!profile.skipped.length&&<details><summary>Skipped fields ({profile.skipped.length})</summary>
            {profile.skipped.map((key,i)=><small key={i}>{key}</small>)}</details>}
        </details>}
        </div>
        </div>
        {review&&plate.change?<div className="reviewPlate">
          {texture?<img src={texture.texture} alt="Reviewed license plate"/>:
            renderError?<div role="alert">{renderError}</div>:<LoaderCircle className="spin"/>}
        </div>:visible&&profile&&(problem?<div className="dynMessage">Check {problem} to resume estimates.</div>:
          <Performance setup={{...base,...edits}} rival={rival??base} against={against}
            choose={id=>{setOpponent(undefined);setComparisonError("");setAgainst(id)}}
            opponents={[{name:"original",title:"Original setup"},{name:"saved",title:"Saved setup"},
              {name:"donor",title:"Donor · "+profile.donor},...opponents]}
            loading={!rival} error={comparisonError}/>)}
      </div>}
    {error&&<div role="alert" className="tuneError">{error}</div>}
    </>}
    <div className={"tuneActions"+(design&&!review?" designActions":"")}>
      {busy?<><LoaderCircle className="spin" size={17}/>{stage||"Rebuilding…"}</>:review?<>
        <button onClick={()=>setReview(false)}>Back to edits</button>
        <button className="tuneApply" disabled={!count||!!problem||!!plate.change&&!texture} onClick={submit}>{installed?"Apply and reinstall":"Apply and rebuild"}</button>
      </>:<>
        {design?plate.actions:profile&&<button onClick={()=>{setDraft({});setRatioDraft(profile.transmission.ratios.map(fmt));setError("")}} disabled={!Object.keys(draft).length&&!gearbox?.modified}><RotateCcw size={15}/>Reset handling</button>}
        {problem?<button onClick={()=>go(bad?labels[bad.key][0]:"Transmission")}>Check {problem}</button>:<span>{count} pending</span>}
        <button className="tuneApply" disabled={!!problem||!count||plate.pending} onClick={()=>setReview(true)}>Review changes<ChevronRight size={17}/></button>
      </>}
    </div>
  </div>}
