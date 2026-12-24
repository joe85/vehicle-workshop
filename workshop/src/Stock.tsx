import { useEffect, useLayoutEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { CarFront, ChevronRight, FolderOpen, LoaderCircle, Search, X } from "lucide-react"
import type { TFunction } from "i18next"
import { useTranslation } from "react-i18next"
import catalog from "./stock.json"

type Model = typeof catalog[number]
export const stockCategories=["", ...[...new Set(catalog.map(c=>c.category))].sort()].map(value=>({
  value,count:catalog.filter(c=>!value||c.category===value).length
}))
export function stockCategoryLabel(t:TFunction, value:string){
  return value ? t(`stock.categories.${value}` as never, { defaultValue: value }) : t("stock.allCategories")
}
const photos=new Map<string,Promise<Blob>>()

function photo(key:string){
  let request=photos.get(key)
  if(!request){
    request=invoke<ArrayBuffer>("stock_image",{key})
      .then(bytes=>new Blob([bytes],{type:"image/png"}))
      .catch(error=>{photos.delete(key);throw error})
  }
  photos.delete(key)
  photos.set(key,request)
  if(photos.size>36)photos.delete(photos.keys().next().value!)
  return request
}

export function Picture({car,ready,compact=false}:{car:Model;ready:boolean;compact?:boolean}){
  const { t } = useTranslation()
  const frame=useRef<HTMLSpanElement>(null)
  const [url,setUrl]=useState("")
  const [failed,setFailed]=useState(false)
  useEffect(()=>{
    if(!ready||!car.key)return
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
      setFailed(false)
      photo(car.key).then(blob=>{
        if(id!==version)return
        current=URL.createObjectURL(blob)
        setUrl(current)
      }).catch(()=>{if(id===version)setFailed(true)})
    },{rootMargin:"180px"})
    observer.observe(frame.current!)
    return ()=>{observer.disconnect();release()}
  },[ready,car.key])
  return <span className="stockPicture" ref={frame}>
    {url?<img src={url} alt={car.title}/>:!car.key||failed||!ready?
      compact?<CarFront size={26} strokeWidth={1.4}/>:<><CarFront size={40} strokeWidth={1.2}/>{car.key?t("stock.photoUnavailable"):t("stock.noPhoto")}</>:
      <LoaderCircle className="spin" size={26}/>}
  </span>
}

type Props={category:string;setCategory:(value:string)=>void;motion:boolean;expand:(source:HTMLImageElement,dialog:HTMLDialogElement)=>void|(()=>void)}
export function Stock({category,setCategory,motion,expand}:Props){
  const { t } = useTranslation()
  const [ready,setReady]=useState(false)
  const [message,setMessage]=useState("")
  const [query,setQuery]=useState("")
  const [selected,select]=useState<Model>()
  const dialog=useRef<HTMLDialogElement>(null)
  const origin=useRef<HTMLImageElement|null>(null)
  async function connect(choose:boolean){
    try{
      if(await invoke<boolean>("stock_store",{choose})){
        photos.clear()
        setReady(true)
        setMessage("")
      }
    }catch(error){setMessage(String(error))}
  }
  useEffect(()=>{void connect(false)},[])
  useLayoutEffect(()=>{
    const el=dialog.current
    if(!el)return
    if(!selected){el.close();return}
    el.showModal()
    if(motion&&origin.current)return expand(origin.current,el)
  },[selected])
  const term=query.trim().toLowerCase()
  const cars=catalog.filter(c=>(!category||category===c.category)&&
    [c.make,c.title,c.model,c.category].join(" ").toLowerCase().includes(term))
  return <>
    <div className="bar stockBar">
      <h2>{t("stock.title")} <span>{cars.length}</span></h2>
      <select aria-label={t("stock.categoryAria")} value={category} onChange={e=>setCategory(e.target.value)}>
        {stockCategories.map(({value})=><option key={value} value={value}>{stockCategoryLabel(t,value)}</option>)}
      </select>
      <label><Search size={18}/><input aria-label={t("stock.searchAria")} placeholder={t("stock.searchPlaceholder")} value={query} onChange={e=>setQuery(e.target.value)}/></label>
    </div>
    {message&&<div role="alert">{message}<button onClick={()=>connect(true)}><FolderOpen size={18}/>{t("stock.chooseGameFolder")}</button></div>}
    {!cars.length&&<p>{t("stock.noMatch")}</p>}
    <div className="grid stockGrid">{cars.map(c=>
      <button className="card" key={c.model} onClick={e=>{
        origin.current=e.currentTarget.querySelector("img")
        select(c)
      }}>
        <Picture car={c} ready={ready}/>
        <span className="info">
          <strong>{[c.make,c.title].filter(Boolean).join(" ")}</strong><ChevronRight size={18}/>
          <small>{stockCategoryLabel(t,c.category)}<em/>{c.model}</small>
        </span>
      </button>)}</div>
    <dialog className="details stockDetails" ref={dialog} aria-label={selected?.title} onClose={()=>select(undefined)}>
      {selected&&<article>
        <button className="close" aria-label={t("common.close")} onClick={()=>select(undefined)}><X/></button>
        <div className="vehicleTitle"><h2>{selected.title}</h2></div>
        <div className="stage"><Picture car={selected} ready={ready}/></div>
        <dl>{[[t("stock.manufacturer"),selected.make||t("common.unknown")],[t("stock.category"),stockCategoryLabel(t,selected.category)],[t("stock.spawnName"),selected.model]].map(([label,value])=>
          <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
      </article>}
    </dialog>
  </>
}
