import {useEffect, useState} from "react"
import {invoke} from "@tauri-apps/api/core"
import {Eye, LoaderCircle, Pencil, RotateCcw, Undo2} from "lucide-react"
import {useTranslation} from "react-i18next"

export type Identifier = { make:string; model:string }
type Names = { original:Identifier; saved:Identifier }
const same=(a:Identifier,b:Identifier)=>a.make===b.make&&a.model===b.model
const fields=["make","model"] as const
const bytes=new TextEncoder()

export function useIdentifier(vehicle:string,busy:boolean,queued?:Identifier){
  const {t}=useTranslation()
  const [data,setData]=useState<Names>()
  const [draft,setDraft]=useState<Identifier>({make:"",model:""})
  const [error,setError]=useState("")
  const [attempt,retry]=useState(0)
  useEffect(()=>{
    let live=true
    setError("")
    invoke<Names>("car_identifier",{name:vehicle}).then(names=>{
      if(!live)return
      setData(names)
      setDraft(queued??names.saved)
    }).catch(e=>{if(live)setError(String(e))})
    return ()=>{live=false}
  },[vehicle,attempt])

  const value={make:draft.make.trim(),model:draft.model.trim()}
  const dirty=!!data&&!same(value,data.saved)
  const invalid=fields.some(key=>bytes.encode(value[key]).length>255||/\p{Cc}/u.test(value[key]))
  const actions=data&&<>
    <button disabled={busy||!dirty} onClick={()=>setDraft(data.saved)}>
      <Undo2 size={16}/>{t("identifier.reset")}
    </button>
    <button disabled={busy||same(value,data.original)} onClick={()=>setDraft(data.original)}>
      <RotateCcw size={16}/>{t("identifier.restore")}
    </button>
  </>
  const editorView=error?<div className="plateAvailability" role="alert">
    <p>{error}</p><button className="outline" onClick={()=>retry(n=>n+1)}>{t("plate.retry")}</button>
  </div>:!data?<div className="plateAvailability" role="status"><LoaderCircle className="spin"/></div>:
    <div className="platePanel identifierPanel">
      <h3>{t("identifier.title")}<span><Eye size={19}/>{t("plate.preview")}</span></h3>
      <div className="plateStudio identifierStudio">
        <div className="identifierCard">
          {fields.map(key=><label key={key}>
            <span>{t(`identifier.${key}`)}</span>
            <input aria-label={t(`identifier.${key}`)} disabled={busy} value={draft[key]}
              placeholder={t("identifier.donor")} autoComplete="off" spellCheck={false}
              onFocus={event=>event.currentTarget.select()} maxLength={255}
              onChange={event=>setDraft({...draft,[key]:event.target.value})}/>
            <Pencil size={16}/>
          </label>)}
        </div>
        {invalid?<div className="tuneError" role="alert">{t("identifier.invalid")}</div>:
          <p>{t("identifier.hint")}</p>}
      </div>
    </div>
  const summary=data&&fields.filter(k=>value[k]!==data.saved[k]).map(k=>
    <small key={k}>{t(`identifier.${k}`)} · {data.saved[k]||t("identifier.donor")} → <b>{value[k]||t("identifier.donor")}</b></small>)
  return {actions,editorView,dirty,invalid,summary,change:dirty?value:undefined}
}
