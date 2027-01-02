import { useEffect, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { ChevronRight, LoaderCircle, RotateCcw, SlidersHorizontal, Palette, AudioLines, RectangleEllipsis, IdCard, Wrench, PaintBucket, Lightbulb, Layers } from "lucide-react"
import { useTranslation } from "react-i18next"
import { Performance } from "./Performance"
import { stockGears, type Transmission } from "./simulation"
import { TransmissionEditor, savedRatios, transmissionEdits } from "./Transmission"
import {useIdentifier, type Identifier} from "./CarIdentifier"
import {useMods, type ModSelection, type WheelChoice} from "./CarMods"
import {usePaint, type Paint} from "./CarPaint"
import {CarLights, useLights, type LightsConfig} from "./CarLights"
import {CarMaterials, useMaterials, type MaterialsConfig} from "./CarMaterials"
import {usePlateEditor} from "./Customize"
import {renderPlate,original as defaultLayout,type PlateChange} from "./plate"
import {EngineAudio} from "./EngineAudio"
import {DonorPicker} from "./DonorPicker"
import "./tuning.css"

export type Tune = Record<string,number>
type Field = {key:string; min:number; max:number; source:number|null; donor:number[]}
type DonorSetup = {wheels:number; transmission:Transmission; fields:Field[]}
type Profile = DonorSetup & {
  donor:string; recommended:string; donorOverride:string|null; donors:Record<string,DonorSetup>
  handling:string|null; skipped:string[]; overrides:Tune
}
export type Changes={tune?:Tune,donor?:string|null,plate?:PlateChange,restorePlates?:true,identifier?:Identifier,mods?:ModSelection,wheels?:WheelChoice,paint?:Paint,lights?:LightsConfig,materials?:MaterialsConfig}
type Props = {name:string; visible:boolean; installed:boolean; handlingSupported?:boolean; busy:boolean; stage:string; opponents:{name:string;title:string}[]; queued?:Changes; apply:(changes:Changes)=>void}

const groups = ["Powertrain","Transmission","Grip","Brakes","Body"] as const
type FieldKey =
  | "fDriveBiasFront"
  | "fEngineTorqueMultiplier"
  | "fEngineInertia"
  | "fInitialDragCoeff"
  | "fSteeringLock"
  | "fTractionBiasFront"
  | "fLowSpeedTractionLossMult"
  | "fBrakeForce"
  | "fBrakeBiasFront"
  | "fHandBrakeForce"
  | "fMass"
  | "vecCentreOfMassOffset.x"
  | "vecCentreOfMassOffset.y"
  | "vecCentreOfMassOffset.z"
  | "vecInertiaMultiplier.x"
  | "vecInertiaMultiplier.y"
  | "vecInertiaMultiplier.z"
  | "fOilVolume"
// Slider ranges favor ordinary cars. The number input accepts the full converter range.
const fieldMeta:Record<string,[typeof groups[number],number,number?]> = {
  fDriveBiasFront:["Powertrain",.01],
  fEngineTorqueMultiplier:["Powertrain",1,1200],
  fEngineInertia:["Powertrain",.005,1],
  fInitialDragCoeff:["Powertrain",.1,25],
  fSteeringLock:["Grip",.5],
  fTractionBiasFront:["Grip",.005],
  fLowSpeedTractionLossMult:["Grip",.05,4],
  fBrakeForce:["Brakes",.01,3],
  fBrakeBiasFront:["Brakes",.005],
  fHandBrakeForce:["Brakes",.01,3],
  fMass:["Body",1,5000],
  "vecCentreOfMassOffset.x":["Body",.005],
  "vecCentreOfMassOffset.y":["Body",.005],
  "vecCentreOfMassOffset.z":["Body",.005],
  "vecInertiaMultiplier.x":["Body",.01,4],
  "vecInertiaMultiplier.y":["Body",.01,4],
  "vecInertiaMultiplier.z":["Body",.01,4],
  fOilVolume:["Body",.1,20],
}
const fmt=(n:number)=>String(Number(n.toFixed(5)))
const initial=(f:Field)=>f.source??Number(fmt(f.donor[0]))
const baseline=(f:Field)=>f.source!==null?String(f.source):[...new Set(f.donor.map(fmt))].join(" / ")

function original(p:Profile):Tune{
  return {...stockGears(p.transmission),...Object.fromEntries(p.fields.map(f=>[f.key,initial(f)]))}
}

export function TuneCar({name,visible,opponents,installed,handlingSupported=true,busy,stage,queued,apply}:Props){
  const [handlingUnavailable,setHandlingUnavailable]=useState(false)
  const canTuneHandling=handlingSupported&&!handlingUnavailable
  const [section,setSection]=useState<"handling"|"design"|"mods"|"lights"|"materials"|"audio">(handlingSupported?"handling":"design")
  const [part,setPart]=useState<"plate"|"id"|"paint">(handlingSupported?"plate":"paint")
  const identifier=useIdentifier(name,busy,queued?.identifier)
  const [review,setReview]=useState(!!queued)
  const mods=useMods(name,busy,canTuneHandling,visible&&section==="mods"&&!review,queued?.mods,queued?.wheels)
  useEffect(()=>{
    if(!canTuneHandling&&mods.available)setSection(prev=>(prev==="handling"||(prev==="design"&&!queued?.plate&&!queued?.identifier&&!queued?.paint))?"mods":prev)
    else if(!canTuneHandling)setSection(prev=>prev==="handling"?"design":prev)
  },[canTuneHandling,mods.available])
  const paint=usePaint(name,busy,queued?.paint)
  const lights=useLights(name,busy,visible&&section==="lights"&&!review,queued?.lights,mods.change??queued?.mods)
  const materials=useMaterials(name,busy,visible&&section==="materials"&&!review,queued?.materials,mods.change??queued?.mods)
  const plate=usePlateEditor(name,busy,queued?.restorePlates?null:queued?.plate)
  const [texture,setTexture]=useState<PlateChange>()
  const [renderError,setRenderError]=useState("")
  const { t } = useTranslation()
  const fieldLabel=(key:string)=>t(`tune.fields.${key as FieldKey}.label`)
  const fieldHelp=(key:string)=>t(`tune.fields.${key as FieldKey}.help`)
  const groupLabel=(g:typeof groups[number])=>t(`tune.groups.${g}`)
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
  const [saved,setSaved]=useState<Profile>()
  const [choice,setChoice]=useState<string|null>(null)
  const donor=choice??saved?.recommended
  const profile=saved&&donor?{...saved,...saved.donors[donor],donor}:undefined
  const donorChanged=!!saved&&choice!==saved.donorOverride
  const [error,setError]=useState("")
  const [group,setGroup]=useState<string>(groups[0])
  const [draft,setDraft]=useState<Record<string,string>>({})
  const [ratioDraft,setRatioDraft]=useState<string[]>()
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
    if(!handlingSupported)return
    let active=true
    invoke<Profile>("car_tuning",{name}).then(p=>{
      if(!active)return
      const values=queued?.tune??p.overrides
      const selected=queued?.tune?queued.donor??null:p.donorOverride
      setChoice(selected)
      setRatioDraft(savedRatios(p.donors[selected??p.recommended].transmission,values))
      setDraft(Object.fromEntries(Object.entries(values).filter(([k])=>p.fields.some(f=>f.key===k)).map(([k,v])=>[k,String(v)])))
      setSaved(p)
    }).catch(e=>{
      if(!active)return
      const msg=String(e)
      if(msg.includes("supported handling profile")){
        setHandlingUnavailable(true)
        setError("")
      }else{
        setError(msg)
      }
    })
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
  const handlingCount=changed.length+(gearbox?.changes.length??0)+Number(donorChanged)
  function chooseDonor(next:string|null){
    // Stock gears follow the donor. Keep explicitly edited ratios.
    if(saved&&!gearbox?.modified)setRatioDraft(savedRatios(saved.donors[next??saved.recommended].transmission,{}))
    setChoice(next)
  }
  const count=handlingCount+Number(plate.dirty)+Number(identifier.dirty)+mods.changeCount+Number(paint.dirty)+Number(lights.dirty)+Number(materials.dirty)
  function submit(){
    const changes:Changes={}
    if(handlingCount){
      changes.tune=edits
      changes.donor=choice
    }
    if(plate.change===null)changes.restorePlates=true
    else if(plate.change){
      if(!texture)return
      changes.plate=texture
    }
    if(identifier.change)changes.identifier=identifier.change
    if(mods.change)changes.mods=mods.change
    if(mods.wheelChange)changes.wheels=mods.wheelChange
    if(paint.change)changes.paint=paint.change
    if(lights.dirty)changes.lights=lights.value
    if(materials.dirty)changes.materials=materials.value
    apply(changes)
  }
  const bad=fields.find(invalid)
  const problem=bad?fieldLabel(bad.key):gearbox?.error?groupLabel("Transmission"):undefined
  const bias=fields.find(f=>f.key==="fDriveBiasFront")
  const front=bias&&!invalid(bias)?Number(value(bias))*100:null
  function edit(key:string,v?:string){
    const next={...draft}
    if(v===undefined)delete next[key]
    else next[key]=v
    setDraft(next)
    setError("")
  }
  function go(to:string){setGroup(to);setSection("handling");setReview(false)}
  const base=profile?original(profile):{}
  const rival=against==="original"?base:against==="saved"&&saved?{...original(saved),...saved.overrides}:
    against==="donor"?{...base,...Object.fromEntries(fields.map(f=>[f.key,f.donor[0]]))}:opponent
  const layout=plate.change?.layout??defaultLayout
  const design=section==="design"
  const modding=section==="mods"
  return <div className="tune">
    {!review&&<div className="tuneNav tuneSections" role="group" aria-label={t("tune.sections")}>
      {canTuneHandling&&<button aria-pressed={section==="handling"} onClick={()=>setSection("handling")}><SlidersHorizontal size={18}/>{t("tune.handling")}{!!handlingCount&&<i/>}</button>}
      <button aria-pressed={design} onClick={()=>setSection("design")}><Palette size={18}/>{t("tune.design")}{(plate.dirty||identifier.dirty||paint.dirty)&&<i/>}</button>
      {mods.available&&<button aria-pressed={modding} onClick={()=>setSection("mods")}><Wrench size={18}/>{t("mods.title")}{mods.dirty&&<i/>}</button>}
      <button aria-pressed={section==="lights"} onClick={()=>setSection("lights")}><Lightbulb size={18}/>{t("tune.lights.tab")}{lights.dirty&&<i/>}</button>
      <button aria-pressed={section==="materials"} onClick={()=>setSection("materials")}><Layers size={18}/>{t("tune.materials.tab")}{materials.dirty&&<i/>}</button>
      <button aria-pressed={section==="audio"} onClick={()=>setSection("audio")}><AudioLines size={18}/>{t("audio.tab")}</button>
    </div>}
    {section==="audio"&&!review?(visible&&<EngineAudio key={name} name={name}/>):section==="lights"&&!review?<CarLights lights={lights} busy={busy}/>:section==="materials"&&!review?<CarMaterials materials={materials} busy={busy} onGoLights={()=>setSection("lights")}/>:design&&!review?<div className="labView customize">
      <div className="tuneNav" role="group" aria-label={t("identifier.categories")}>
        <button aria-pressed={part==="plate"} onClick={()=>setPart("plate")}>
          <RectangleEllipsis size={18}/>{t("plate.title")}{plate.dirty&&<i/>}
        </button>
        <button aria-pressed={part==="id"} onClick={()=>setPart("id")}>
          <IdCard size={18}/>{t("identifier.title")}{identifier.dirty&&<i/>}
        </button>
        <button aria-pressed={part==="paint"} onClick={()=>setPart("paint")}>
          <PaintBucket size={18}/>{t("paint.title")}{paint.dirty&&<i/>}
        </button>
      </div>
      {part==="id"?identifier.editorView:part==="paint"?paint.editorView:plate.editorView}
    </div>:modding&&!review?<div className="labView customize modsView">
      {mods.editorView}
    </div>:<>
    {!profile&&!error&&!review&&<div className="tuneLoading"><LoaderCircle className="spin"/>{t("tune.readingHandling")}</div>}
    {(profile||review)&&<div className="tuneBody">
        <div className="tuneControls">
      {!review&&<div className="tuneNav">
        {groups.map(g=><button key={g} aria-pressed={group===g} onClick={()=>go(g)}>{groupLabel(g)}
          {(g==="Transmission"?!!gearbox?.changes.length:changed.some(f=>fieldMeta[f.key][0]===g))&&<i/>}</button>)}
      </div>}
        <div className="tuneList" key={review?"review":group}>
          {review?<div className="tuneReview">
            <h3>{t("tune.pendingChange", { count })}</h3>
            {donorChanged&&saved&&<button disabled={busy} onClick={()=>go("Powertrain")}>
              {t("tune.donor")}<span>{saved.donor} → <b>{donor}</b></span>
            </button>}
            {changed.map(f=><button key={f.key} disabled={busy} onClick={()=>go(fieldMeta[f.key][0])}>
              {fieldLabel(f.key)}<span>{profile?.overrides[f.key]??baseline(f)} → <b>{edits[f.key]??baseline(f)}</b></span>
            </button>)}
            {gearbox?.changes.map(c=><button key={c.label} disabled={busy} onClick={()=>go("Transmission")}>
              {c.label}<span>{c.from} → <b>{c.to}</b></span>
            </button>)}
            {plate.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setSection("design");setPart("plate")}}>
              {t("plate.title")}<span>{plate.change?<><b>{plate.change.text||t("plate.blank")}</b> · {plate.change.background==="texas"?t("plate.texas"):plate.change.name}
                <small>{layout.size}% · X {layout.x}% · Y {layout.y}%</small></>:t("plate.restore")}</span>
            </button>}
            {identifier.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setSection("design");setPart("id")}}>
              {t("identifier.title")}<span className="identifierSummary">{identifier.summary}</span>
            </button>}
            {mods.reviewItems.map(item=><button key={item.type} disabled={busy} onClick={()=>{setReview(false);setSection("mods");mods.selectCategory(item.type)}}>
              {item.category}<span>{item.from} → <b>{item.to}</b></span>
            </button>)}
            {paint.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setSection("design");setPart("paint")}}>
              {t("paint.title")}<span>{paint.summary}</span>
            </button>}
            {lights.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setSection("lights")}}>
              {t("tune.lights.tab")}<span>{t("tune.lights.overrideCount", { count: lights.overrides.length })}</span>
            </button>}
            {materials.dirty&&<button disabled={busy} onClick={()=>{setReview(false);setSection("materials")}}>
              {t("tune.materials.tab")}<span>{t("tune.materials.overrideCount", { count: materials.overrides.length })}</span>
            </button>}
            {installed?<p className="saveRisk">{t("tune.installedRisk")}</p>:
              <p>{t("tune.uninstalledNote")}</p>}
          </div>:!profile?null:group==="Transmission"?<TransmissionEditor box={profile.transmission} donor={profile.donor}
            ratios={ratios} setRatios={values=>{setRatioDraft(values);setError("")}}/>:fields.filter(f=>fieldMeta[f.key][0]===group).map(f=>{
            const [,step,limit]=fieldMeta[f.key]
            const label=fieldLabel(f.key)
            const help=fieldHelp(f.key)
            const max=Math.min(f.max,Math.max(limit??f.max,initial(f),invalid(f)?0:Number(value(f))))
            return <div key={f.key} className="tuneField">
              <div className="tuneRow">
                <label htmlFor={f.key}>{label}<small>{f.key}</small></label>
                <input type="number" id={f.key} min={f.min} max={f.max} step="any" aria-invalid={invalid(f)}
                  value={value(f)} onChange={e=>edit(f.key,e.target.value)}/>
                <button title={t("tune.resetToOriginal")} aria-label={t("tune.resetFieldAria", { label })} disabled={draft[f.key]===undefined}
                  onClick={()=>edit(f.key)}><RotateCcw size={16}/></button>
              </div>
              <p>{help}</p>
              {f===bias&&front!==null&&<div className="driveSplit">
                <span>{front===100?"FWD":front===0?"RWD":"AWD"}</span>
                <span>{t("tune.driveSplit", { front: fmt(front), rear: fmt(100-front) })}</span>
              </div>}
              <input aria-label={t("tune.sliderAria", { label })} type="range" step={step} min={f.min} max={max}
                value={invalid(f)?initial(f):Number(value(f))} onChange={e=>edit(f.key,e.target.value)}/>
              <div className="tuneScale"><span>{f.min}</span>
                {invalid(f)?<b>{t("tune.enterRange", { min: f.min, max: f.max })}</b>:<span>{f.source===null?t("tune.donor"):t("tune.imported")} · {baseline(f)}{override(f)&&<b> · {t("tune.tuned")}</b>}</span>}
                <span>{fmt(max)}</span>
              </div>
            </div>
          })}
        {profile&&<details className="tuneSummary">
          <summary>{t("tune.handlingSource", { donor: profile.donor })}</summary>
          <p>{profile.handling?t("tune.importedValues", { handling: profile.handling, count: fields.filter(f=>f.source!==null).length }):t("tune.noHandlingMeta")}</p>
          <div className="donorLine">
            <span>{t("tune.donorLabel")}<b>{profile.donor}</b></span>
            <DonorPicker recommended={profile.recommended} selected={choice} donors={profile.donors}
              disabled={busy||review} choose={chooseDonor}/>
          </div>
          <p>{t("tune.gta6SettingsNote")}</p>
          {!!profile.skipped.length&&<details><summary>{t("tune.skippedFields", { count: profile.skipped.length })}</summary>
            {profile.skipped.map((key,i)=><small key={i}>{key}</small>)}</details>}
        </details>}
        </div>
        </div>
        {review&&plate.change?<div className="reviewPlate">
          {texture?<img src={texture.texture} alt={t("plate.alt")}/>:
            renderError?<div role="alert">{renderError}</div>:<LoaderCircle className="spin"/>}
        </div>:visible&&profile&&(problem?<div className="dynMessage">{t("tune.checkToResume", { problem })}</div>:
          <Performance setup={{...base,...edits}} rival={rival??base} against={against}
            choose={id=>{setOpponent(undefined);setComparisonError("");setAgainst(id)}}
            opponents={[{name:"original",title:t("tune.originalSetup")},{name:"saved",title:t("tune.savedSetup")},
              {name:"donor",title:t("tune.donorSetup", { donor: profile.donor })},...opponents]}
            loading={!rival} error={comparisonError}/>)}
      </div>}
    {error&&<div role="alert" className="tuneError">{error}</div>}
    </>}
    <div className={"tuneActions"+((design||modding)&&!review?" designActions":"")}>
      {busy?<><LoaderCircle className="spin" size={17}/>{stage||t("tune.rebuilding")}</>:review?<>
        <button onClick={()=>setReview(false)}>{t("tune.backToEdits")}</button>
        <button className="tuneApply" disabled={!count||!!problem||identifier.invalid||paint.invalid||!!plate.change&&!texture} onClick={submit}>{installed?t("tune.applyAndReinstall"):t("tune.applyAndRebuild")}</button>
      </>:<>
        {design?(part==="id"?identifier.actions:part==="paint"?paint.actions:plate.actions):modding?mods.actions:section==="handling"&&profile&&<button onClick={()=>{setDraft({});setChoice(null);setRatioDraft(savedRatios(profile.donors[profile.recommended].transmission,{}));setError("")}} disabled={!choice&&!Object.keys(draft).length&&!gearbox?.modified}><RotateCcw size={15}/>{t("tune.resetHandling")}</button>}
        {identifier.invalid?<button onClick={()=>{setSection("design");setPart("id")}}>{t("identifier.check")}</button>:
        problem?<button onClick={()=>go(bad?fieldMeta[bad.key][0]:"Transmission")}>{t("tune.checkProblem", { problem })}</button>:<span>{t("tune.pendingCount", { count })}</span>}
        <button className="tuneApply" disabled={!!problem||!count||plate.pending||identifier.invalid||paint.invalid} onClick={()=>setReview(true)}>{t("tune.reviewChanges")}<ChevronRight size={17}/></button>
      </>}
    </div>
  </div>}
