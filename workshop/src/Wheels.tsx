import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react"
import { Channel, invoke } from "@tauri-apps/api/core"
import { Check, ChevronRight, Disc3, Download, Layers, ListChecks, LoaderCircle, Palette, Search, Trash2, Upload, X } from "lucide-react"
import { useTranslation } from "react-i18next"
import { CarMaterials, useWheelMaterials } from "./CarMaterials"

type Wheel={id:string;name:string;pack:string;picture:string|null;installed:boolean;color:string}
// The game has few fixed wheel paints. These are the ones the converter knows, as they look in the game.
const colors=[["original",""],["paintable",""],["chrome","#c9ccd1"],["gold","#d1a946"],["tan","#bda98a"],
  ["red","#974a46"],["blue","#495183"],["white","#f4f4f4"],["black","#1b1b1c"]] as const
const photos=new Map<string,Promise<Blob>>()
// A new colour draws the picture again, so each colour has its own place here.
function photo(id:string,color:string){
  const key=id+":"+color
  let request=photos.get(key)
  if(!request){
    request=invoke<ArrayBuffer>("wheel_picture",{id})
      .then(bytes=>new Blob([bytes],{type:"image/png"}))
      .catch(error=>{photos.delete(key);throw error})
  }
  photos.delete(key)
  photos.set(key,request)
  if(photos.size>120)photos.delete(photos.keys().next().value!)
  return request
}

// A library has hundreds of wheels, so only the pictures near the window are loaded.
function Picture({wheel}:{wheel:Wheel}){
  const frame=useRef<HTMLSpanElement>(null)
  const [url,setUrl]=useState("")
  useEffect(()=>{
    if(!wheel.picture)return
    let version=0, current=""
    const release=()=>{
      version++
      if(current)URL.revokeObjectURL(current)
      current=""
    }
    const observer=new IntersectionObserver(([entry])=>{
      release()
      setUrl("")
      if(!entry.isIntersecting)return
      const id=version
      photo(wheel.id,wheel.color).then(blob=>{
        if(id!==version)return
        current=URL.createObjectURL(blob)
        setUrl(current)
      }).catch(()=>{})
    },{rootMargin:"400px"})
    observer.observe(frame.current!)
    return ()=>{observer.disconnect();release()}
  },[wheel.id,wheel.picture,wheel.color])
  return <span className="wheelPicture" ref={frame}>
    {url?<img src={url} alt={wheel.name}/>:<Disc3 size={40} strokeWidth={1.2}/>}
  </span>
}

type Props={
  root?:string
  busy:boolean
  run:(label:string,action:()=>Promise<void>,report?:(message:string)=>void)=>Promise<void>
  done:(message:string)=>void
  drop:RefObject<((paths:string[])=>void)|null>
}
export function Wheels({root,busy,run,done,drop}:Props){
  const { t } = useTranslation()
  const [wheels,setWheels]=useState<Wheel[]>()
  const [message,setMessage]=useState("")
  const [status,setStatus]=useState("")
  const [query,setQuery]=useState("")
  const [filter,setFilter]=useState("")
  const [picking,setPicking]=useState(false)
  const [picked,setPicked]=useState(new Set<string>())
  const [selection,select]=useState("")
  const [tab,setTab]=useState<"overview"|"materials">("overview")
  const dialog=useRef<HTMLDialogElement>(null)
  const all=wheels??[]
  const selected=all.find(w=>w.id===selection)
  const wheelMat=useWheelMaterials(selected?.id??"",busy,!!selected?.picture&&tab==="materials")
  const packs=useMemo(()=>[...new Set(all.map(w=>w.pack))].sort(),[wheels])
  const count=all.filter(w=>w.installed).length
  const term=query.trim().toLowerCase()
  const shown=all.filter(w=>(!filter||(filter==="installed"?w.installed:filter==="pack:"+w.pack))&&
    (w.name+" "+w.pack).toLowerCase().includes(term))
  shown.sort((a,b)=>Number(b.installed)-Number(a.installed)||a.name.localeCompare(b.name,undefined,{numeric:true}))
  const chosen=all.filter(w=>picked.has(w.id))
  const toInstall=chosen.filter(w=>!w.installed&&w.picture)
  const toRemove=chosen.filter(w=>w.installed)

  async function refresh(){setWheels(await invoke<Wheel[]>("wheel_library"))}
  useEffect(()=>{void refresh().catch(e=>setMessage(String(e)))},[])
  useLayoutEffect(()=>{
    if(selected)dialog.current?.showModal()
    else dialog.current?.close()
  },[selected?.id])
  useEffect(()=>{setTab("overview")},[selected?.id])
  useEffect(()=>{
    if(!picking)return
    function exit(e:KeyboardEvent){if(e.key==="Escape"&&!document.querySelector("dialog[open]"))stopPicking()}
    window.addEventListener("keydown",exit)
    return ()=>window.removeEventListener("keydown",exit)
  },[picking])
  function stopPicking(){setPicking(false);setPicked(new Set())}

  function add(paths?:string[]){
    void run(t("wheels.importing"),async()=>{
      const files=paths??await invoke<string[]|null>("choose_wheel_files")
      if(!files?.length)return
      setStatus(t("wheels.unpacking"))
      try{
        const progress=new Channel<string>()
        progress.onmessage=()=>setStatus(t("wheels.drawing"))
        const [added,known]=await invoke<[number,number]>("import_wheels",{paths:files,progress})
        await refresh()
        done(t(known?"wheels.importedKnown":"wheels.imported",{count:added,known}))
      }finally{setStatus("")}
    },setMessage)
  }
  function change(list:Wheel[],install:boolean){
    if(!root||!list.length)return
    void run(t(install?"wheels.installing":"wheels.uninstalling"),async()=>{
      setStatus(t(install?"wheels.installing":"wheels.uninstalling"))
      let ready=0
      try{
        const progress=new Channel<string>()
        progress.onmessage=text=>setStatus(text==="register"?t("wheels.registering"):
          t("wheels.converted",{current:++ready,total:list.length,name:text.replace(/^wheel:/,"")}))
        const warning=await invoke<string|null>("change_wheels",{root,ids:list.map(w=>w.id),install,progress})
        stopPicking()
        if(warning)setMessage(warning)
        else done(t(install?"wheels.installed":"wheels.uninstalled",{count:list.length}))
      }finally{setStatus("");await refresh()}
    },setMessage)
  }
  function recolor(wheel:Wheel,color:string){
    if(color===wheel.color||wheel.installed&&!root)return
    void run(t("wheels.coloring"),async()=>{
      setStatus(t("wheels.coloring"))
      try{
        await invoke("color_wheel",{id:wheel.id,color})
        if(wheel.installed)try{
          await invoke("change_wheels",{root,ids:[wheel.id],install:true,progress:new Channel<string>()})
        }catch(error){
          // The game still has the old colour, so the library keeps it as well.
          await invoke("color_wheel",{id:wheel.id,color:wheel.color})
          throw error
        }
        done(t(wheel.installed?"wheels.coloredInGame":"wheels.colored",{name:wheel.name}))
      }finally{setStatus("");await refresh()}
    },setMessage)
  }
  function remove(list:Wheel[]){
    if(!list.length)return
    const anyInstalled=list.some(w=>w.installed)
    if(anyInstalled&&!root)return
    void run(t("wheels.deleting"),async()=>{
      setStatus(t("wheels.deleting"))
      try{
        await invoke("delete_wheels",{root:root??null,ids:list.map(w=>w.id),anyInstalled})
        if(selected&&list.some(w=>w.id===selected.id))select("")
        stopPicking()
        done(t("wheels.deleted",{count:list.length}))
      }finally{setStatus("");await refresh()}
    },setMessage)
  }
  function saveMaterials(){
    if(!selected||!wheelMat.dirty||selected.installed&&!root)return
    void run(t("wheels.savingMaterials"),async()=>{
      setStatus(t("wheels.savingMaterials"))
      try{
        await invoke("save_wheel_materials",{id:selected.id,materials:wheelMat.value})
        if(selected.installed){
          await invoke("change_wheels",{root,ids:[selected.id],install:true,progress:new Channel<string>()})
        }
        wheelMat.markSaved()
        done(t(selected.installed?"wheels.materialsInGame":"wheels.materialsSaved",{name:selected.name}))
      }finally{setStatus("");await refresh()}
    },setMessage)
  }
  drop.current=add
  useEffect(()=>()=>{drop.current=null},[])
  const blocked=busy||!root

  return <>
    <div className={"bar stockBar wheelBar"+(picking?" selecting":"")}>
      {picking?<div className="selectionActions">
        <h2 aria-live="polite">{t("bulk.count",{count:chosen.length})}</h2>
        <button className="installPicked" disabled={blocked||!toInstall.length} onClick={()=>change(toInstall,true)}>
          <Download size={16}/>{t("bulk.install",{count:toInstall.length})}</button>
        <button className="outline" disabled={blocked||!toRemove.length} onClick={()=>change(toRemove,false)}>
          <X size={16}/>{t("wheels.uninstallCount",{count:toRemove.length})}</button>
        <button className="deletePicked" disabled={busy||!chosen.length||(chosen.some(w=>w.installed)&&!root)} onClick={()=>remove(chosen)}>
          <Trash2 size={16}/>{t("wheels.deleteCount",{count:chosen.length})}</button>
      </div>:<h2>{t("wheels.title")} <span>{shown.length}</span></h2>}
      <select aria-label={t("wheels.filterAria")} value={filter} onChange={e=>setFilter(e.target.value)}>
        <option value="">{t("wheels.all",{count:all.length})}</option>
        <option value="installed">{t("wheels.onlyInstalled",{count})}</option>
        {packs.map(pack=><option key={pack} value={"pack:"+pack}>{pack}</option>)}
      </select>
      <label><Search size={18}/><input aria-label={t("wheels.searchAria")} placeholder={t("wheels.searchPlaceholder")}
        value={query} onChange={e=>setQuery(e.target.value)}/></label>
      <button className="pickToggle" title={t("wheels.select")} aria-label={t("wheels.select")} aria-pressed={picking}
        disabled={!all.length} onClick={()=>picking?stopPicking():setPicking(true)}><ListChecks size={20}/></button>
      <button className="outline" disabled={busy} onClick={()=>add()}><Upload size={16}/>{t("wheels.import")}</button>
    </div>
    <p className="wheelHint">{t("wheels.hint")}</p>
    {status&&<p className="wheelStatus" role="status"><LoaderCircle className="spin" size={18}/>{status}</p>}
    {message&&!selected&&<div role="alert">{message}<button onClick={()=>setMessage("")} aria-label={t("common.dismiss")}><X size={17}/></button></div>}
    {!wheels?!message&&<p>{t("wheels.reading")}</p>:!all.length?<article className="emptyQueue wheelEmpty">
      <Disc3 size={44} strokeWidth={1.4}/><h3>{t("wheels.emptyTitle")}</h3><p>{t("wheels.emptyDescription")}</p>
      <button className="outline" disabled={busy} onClick={()=>add()}><Upload size={17}/>{t("wheels.import")}</button>
    </article>:!shown.length&&<p>{t("wheels.noMatch")}</p>}
    <div className="grid wheelGrid">{shown.map(w=>
      <button className={"card"+(picking&&picked.has(w.id)?" picked":"")} key={w.id} aria-pressed={picking?picked.has(w.id):undefined}
        onClick={()=>{
          if(!picking){select(w.id);return}
          setPicked(prev=>{const next=new Set(prev);if(!next.delete(w.id))next.add(w.id);return next})
        }}>
        <Picture wheel={w}/>
        <span className="info">
          <strong title={w.name}>{w.name}</strong>
          {picking?<span aria-hidden="true" className="cardCheck">{picked.has(w.id)&&<Check size={14} strokeWidth={3}/>}</span>:<ChevronRight size={18}/>}
          <small><i className={w.installed?"green":w.picture?"gold":"warn"}/>
            {t(w.installed?"vehicle.status.installed":w.picture?"vehicle.status.notInstalled":"wheels.unreadable")}<em/><span>{w.pack}</span></small>
        </span>
      </button>)}</div>
    <dialog className="details wheelDialogWide" ref={dialog} aria-label={selected?.name} onClose={()=>{select("");setMessage("")}}>
      {selected&&<article>
        <button className="close" aria-label={t("common.close")} onClick={()=>select("")}><X/></button>
        <div className="vehicleTitle">
          <h2>{selected.name}</h2>
          <button type="button" className="deleteVehicle" disabled={busy||(selected.installed&&!root)} onClick={()=>remove([selected])}>
            <Trash2 size={16}/>{t("wheels.delete")}
          </button>
          {selected.installed?
            <button type="button" className="outline action remove" disabled={blocked} onClick={()=>change([selected],false)}>{t("wheels.uninstall")}</button>:
            <button type="button" className="action install" disabled={blocked||!selected.picture} onClick={()=>change([selected],true)}>{t("wheels.install")}</button>}
          {selected.picture&&<div className="vehicleTabs" role="group">
            <button type="button" aria-pressed={tab==="overview"} onClick={()=>setTab("overview")}><Palette size={16}/>{t("wheels.tabOverview")}</button>
            <button type="button" aria-pressed={tab==="materials"} onClick={()=>setTab("materials")}><Layers size={16}/>{t("tune.materials.tab")}{wheelMat.dirty?" *":""}</button>
          </div>}
        </div>
        {status&&<p className="wheelStatus" role="status"><LoaderCircle className="spin" size={18}/>{status}</p>}
        {message&&<div role="alert">{message}</div>}
        {tab==="materials"&&selected.picture?<>
          <div className="wheelMatWrap">
            <CarMaterials materials={wheelMat} busy={busy} onGoLights={()=>{}}/>
          </div>
          <div className="wheelMatActions">
            <button type="button" className="install" disabled={busy||!wheelMat.dirty||(selected.installed&&!root)} onClick={saveMaterials}>
              {selected.installed?t("wheels.applyMaterials"):t("wheels.saveMaterials")}
            </button>
          </div>
        </>:<>
          <div className="wheelOverviewGrid">
            <div className="stage"><Picture wheel={selected}/></div>
            <div className="wheelOverviewInfo">
              {selected.picture&&<fieldset className="wheelColors" disabled={busy||selected.installed&&!root}>
                <legend>{t("wheels.color")}</legend>
                <div>{colors.map(([id,css])=><button key={id} type="button" aria-pressed={selected.color===id} onClick={()=>recolor(selected,id)}>
                  {css&&<i style={{background:css}}/>}{t(`wheels.colors.${id}`)}</button>)}</div>
                <small>{t(selected.color==="original"?"wheels.colorOriginal":selected.color==="paintable"?"wheels.colorPaintable":"wheels.colorFixed")}</small>
              </fieldset>}
              <p className="wheelOverviewNote">{t(selected.installed?"wheels.inGame":selected.picture?"wheels.notInGame":"wheels.unreadableDetail")}</p>
            </div>
          </div>
        </>}
      </article>}
    </dialog>
  </>
}