import {useEffect,useState} from "react"
import {invoke} from "@tauri-apps/api/core"
import {LoaderCircle,Undo2} from "lucide-react"
import {useTranslation} from "react-i18next"

/** `original`, `unlocked` or `#rrggbb`. */
export type Paint=string
type PaintInfo={saved:Paint;factory:string|null;fixed:boolean;car:boolean}
const isColour=(paint:string)=>/^#[0-9a-f]{6}$/i.test(paint)
const swatches=["#0d1116","#fffff6","#999da0","#454b4f","#c00e1a","#f27d20","#ffcf20","#155c2d","#2354a1","#0b9cf1","#621276","#df5891"]

export function usePaint(vehicle:string,busy:boolean,queued?:Paint){
  const {t}=useTranslation()
  const [info,setInfo]=useState<PaintInfo>()
  const [draft,setDraft]=useState<Paint>("original")
  const [colour,setColour]=useState("#c00e1a")
  const [error,setError]=useState("")
  const [attempt,retry]=useState(0)
  useEffect(()=>{
    let live=true
    setError("")
    invoke<PaintInfo>("car_paint",{name:vehicle}).then(result=>{
      if(!live)return
      const current=queued??result.saved
      setInfo(result)
      setDraft(current)
      setColour(isColour(current)?current:result.factory??"#c00e1a")
    }).catch(e=>{if(live)setError(String(e))})
    return ()=>{live=false}
  },[vehicle,attempt])

  const custom=draft!=="original"&&draft!=="unlocked"
  const invalid=custom&&!isColour(draft)
  const value=draft.toLowerCase()
  const dirty=!!info&&value!==info.saved
  const label=(paint:Paint)=>paint==="original"?t("paint.original"):paint==="unlocked"?t("paint.unlocked"):paint
  function pick(next:string){
    if(isColour(next))setColour(next)
    setDraft(next)
  }
  const option=(mode:"original"|"unlocked"|"colour",selected:boolean,choose:()=>void,disabled=false)=>
    <button role="radio" aria-checked={selected} disabled={busy||disabled} onClick={choose}>
      <strong>{t(`paint.${mode}`)}</strong><small>{t(`paint.${mode}Help`)}</small>
    </button>
  const actions=info?.car&&<button disabled={busy||!dirty} onClick={()=>pick(info.saved)}><Undo2 size={16}/>{t("paint.reset")}</button>
  const editorView=error?<div className="plateAvailability" role="alert">
    <p>{error}</p><button className="outline" onClick={()=>retry(n=>n+1)}>{t("plate.retry")}</button>
  </div>:!info?<div className="plateAvailability" role="status"><LoaderCircle className="spin"/></div>:
    !info.car?<div className="plateAvailability"><p>{t("paint.carsOnly")}</p></div>:
    <div className="platePanel paintPanel">
      <h3>{t("paint.title")}</h3>
      <div className="paintModes" role="radiogroup" aria-label={t("paint.title")}>
        {option("original",draft==="original",()=>setDraft("original"))}
        {option("unlocked",draft==="unlocked",()=>setDraft("unlocked"),!info.fixed&&draft!=="unlocked")}
        {option("colour",custom,()=>{if(!custom)setDraft(colour)})}
      </div>
      {!info.fixed&&<p>{t("paint.notFixed")}</p>}
      {custom&&<div className="paintColour">
        <input type="color" aria-label={t("paint.colour")} disabled={busy} value={isColour(draft)?draft:colour}
          onChange={e=>pick(e.target.value)}/>
        <input aria-label={t("paint.code")} aria-invalid={invalid} disabled={busy} value={draft} maxLength={7} spellCheck={false}
          autoComplete="off" onChange={e=>pick("#"+e.target.value.replace(/[^0-9a-f]/gi,"").slice(0,6))}/>
        <div role="group" aria-label={t("paint.swatches")}>
          {swatches.map(c=><button key={c} aria-label={c} aria-pressed={value===c} disabled={busy} style={{background:c}} onClick={()=>pick(c)}/>)}
        </div>
        {invalid&&<div className="tuneError" role="alert">{t("paint.invalid")}</div>}
      </div>}
    </div>
  const summary=info&&<>{label(info.saved)} → <b>{label(value)}</b></>
  return {actions,editorView,dirty,invalid,summary,change:dirty?value:undefined}
}
