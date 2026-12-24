import {useMemo, useRef, useState} from "react"
import {invoke} from "@tauri-apps/api/core"
import {Pencil, Search, X} from "lucide-react"
import {useTranslation} from "react-i18next"
import {Picture, stockCategoryLabel} from "./Stock"
import catalog from "./stock.json"

const stockByModel=new Map(catalog.map(car=>[car.model,car]))

type Props = {
  recommended:string
  donors:Record<string,{wheels:number}>
  selected:string|null
  disabled:boolean
  choose:(donor:string|null)=>void
}

export function DonorPicker({recommended, donors, selected, disabled, choose}:Props){
  const {t}=useTranslation()
  const dialog=useRef<HTMLDialogElement>(null)
  const search=useRef<HTMLInputElement>(null)
  const list=useRef<HTMLDivElement>(null)
  const [open,setOpen]=useState(false)
  const [photos,setPhotos]=useState(false)
  const [query,setQuery]=useState("")
  const [choice,setChoice]=useState<string|null>(null)
  function edit(){
    setChoice(selected)
    setQuery("")
    if(list.current)list.current.scrollTop=0
    setOpen(true)
    dialog.current?.showModal()
    search.current?.focus()
    if(!photos)invoke<boolean>("stock_store",{choose:false}).then(setPhotos).catch(()=>setPhotos(false))
  }
  const cars=useMemo(()=>Object.keys(donors).map(model=>{
    const car=stockByModel.get(model)
    const category=car?stockCategoryLabel(t,car.category):""
    const title=car?(car.make+" "+car.title).trim():model
    return {model,car,category,title}
  }).sort((a,b)=>a.title.localeCompare(b.title)),[donors,t])
  const terms=query.toLowerCase().trim().split(/\s+/)
  const others=cars.filter(c=>c.model!==recommended&&terms.every(term=>
    [c.title,c.model,c.category].join(" ").toLowerCase().includes(term)))
  function row({model,car,category,title}:typeof cars[number]){
    const value=model===recommended?null:model
    return <label key={model} className="donorOption">
      <input type="radio" name="donor" checked={choice===value} onChange={()=>setChoice(value)}/>
      {car&&<span aria-hidden="true"><Picture car={car} ready={photos} compact/></span>}
      <span className="donorName">{title}<small>{model}</small></span>
      <span className="donorClass">{category}{donors[model].wheels!==4&&<small>{t("tune.donorWheels",{count:donors[model].wheels})}</small>}</span>
    </label>
  }
  return <>
    <button className="donorEdit" type="button" disabled={disabled} aria-haspopup="dialog"
      aria-label={t("tune.editDonor")} title={t("tune.editDonor")} onClick={edit}><Pencil size={15}/></button>
    <dialog ref={dialog} className="donorPicker" aria-labelledby="donorTitle" onClose={e=>{if(!e.currentTarget.open)setOpen(false)}}>
      <div className="donorContent">
        <div className="donorHeader">
          <h2 id="donorTitle">{t("tune.editDonor")}</h2>
          <button type="button" aria-label={t("common.close")} onClick={()=>dialog.current?.close()}><X size={20}/></button>
        </div>
        <p>{t("tune.donorHelp")}</p>
        <h3>{t("tune.recommended")}</h3>
        {open&&cars.filter(c=>c.model===recommended).map(row)}
        <h3>{t("tune.otherDonors")} <span aria-live="polite">({others.length})</span></h3>
        <label className="donorSearch"><Search size={17}/>
          <input type="search" ref={search} value={query} aria-label={t("tune.searchDonors")}
            placeholder={t("tune.searchDonors")} onChange={e=>{setQuery(e.target.value);if(list.current)list.current.scrollTop=0}}/>
        </label>
        <div className="donorList" ref={list}>
          {open&&others.map(row)}
          {!others.length&&<p role="status">{t("tune.noDonors")}</p>}
        </div>
      </div>
      <div className="donorFooter">
        <button type="button" onClick={()=>dialog.current?.close()}>{t("common.cancel")}</button>
        <button type="button" className="tuneApply" disabled={disabled||choice===selected}
          onClick={()=>{choose(choice);dialog.current?.close()}}>
          {choice===null?t("tune.useRecommended"):t("tune.useDonor",{donor:choice})}
        </button>
      </div>
    </dialog>
  </>
}
