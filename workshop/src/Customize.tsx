import {useTranslation} from "react-i18next"
import {useEffect,useRef,useState} from "react"
import {invoke} from "@tauri-apps/api/core"
import {Eye,LoaderCircle,Pencil,RectangleEllipsis,RotateCcw,Upload} from "lucide-react"
import {artwork,sameLayout,type Layout,layout,lettering,loadPlateFont,texas,upload,type Background,type Design} from "./plate"
import {LayoutControls,LetterBox} from "./PlateLayout"
import "./customize.css"

export function usePlateEditor(vehicle:string,busy:boolean,queued?:Design|null){
  const {t}=useTranslation()
  const [support,setSupport]=useState<"checking"|"available"|"missing"|"error">("checking")
  const [attempt,retry]=useState(0)
  const [restore,setRestore]=useState(queued===null)
  const [applied,setApplied]=useState(false)
  const [saved,setSaved]=useState<Design>()
  const [draft,setDraft]=useState<Design>({...texas,text:""})
  const [choices,setChoices]=useState<Background[]>([texas])
  const [pending,setPending]=useState(false)
  const [error,setError]=useState("")
  const file=useRef<HTMLInputElement>(null)
  const editor=useRef<HTMLInputElement>(null)
  useEffect(()=>{
    let live=true
    setSupport("checking")
    setError("")
    Promise.all([
      invoke<boolean>("car_plate_support",{name:vehicle}),
      invoke<Design|null>("car_plate",{name:vehicle})
    ]).then(async([available,value])=>{
      if(!live)return
      setApplied(value!==null)
      if(!available){
        setSupport("missing")
        return
      }
      await loadPlateFont()
      if(!live)return
      if(value?.layout&&![value.layout.size,value.layout.x,value.layout.y].every(Number.isFinite))
        throw new Error(t("plate.invalidLayout"))
      const initial=value??{...texas,text:""}
      if(typeof initial.text!=="string"||typeof initial.name!=="string"||
        !(initial.background==="texas"||initial.background?.startsWith("data:image/png;base64,")))
        throw new Error(t("plate.invalidDesign"))
      for(const item of [initial,queued]){
        if(item)setChoices(prev=>prev.some(b=>b.background===item.background)?prev:[...prev,item])
      }
      setSupport("available")
      setSaved(initial)
      setDraft(queued??initial)
    }).catch(e=>{
      if(live){setSupport("error");setError(String(e))}
    })
    return ()=>{live=false}
  },[vehicle,attempt])

  const locked=busy||pending||!saved||restore
  const dirty=restore||support==="available"&&!!saved&&(saved.text!==draft.text||saved.background!==draft.background||!sameLayout(saved.layout,draft.layout))
  const geometry=layout(draft.text,draft.layout)
  function change(value:Layout){
    setDraft({...draft,layout:layout(draft.text,value).value})
    setError("")
  }
  function choose({name,background}:Background){
    setDraft(current=>({...current,name,background}))
    setError("")
  }
  async function add(file:File){
    setPending(true)
    try{
      const item=await upload(file)
      setChoices(prev=>prev.some(b=>b.background===item.background)?prev:[...prev,item])
      choose(item)
    }catch(e){setError(String(e))}finally{setPending(false)}
  }
  function reset(){
    if(saved)setDraft(saved)
    setRestore(false)
    setError("")
  }
  const actions=<>
    {support==="available"&&<button disabled={busy||pending||!dirty} onClick={reset}><RotateCcw size={16}/>{t("plate.reset")}</button>}
    {applied&&support!=="checking"&&<button disabled={busy||pending} onClick={()=>setRestore(!restore)}>
      {restore?t("plate.undo"):t("plate.restore")}
    </button>}
  </>
  const editorView=<div className="labView customize">
    <div className="tuneNav" role="group" aria-label={t("plate.categories")}>
      <button aria-pressed="true"><RectangleEllipsis size={18}/>{t("plate.title")}</button>
    </div>
    {error&&support==="available"&&<div role="alert" className="tuneError">{error}</div>}
    {restore?<div className="plateRestore">{t("plate.restoreNote")}</div>:
    support!=="available"?<div className="plateAvailability" role={support==="error"?"alert":"status"}>
      {support==="checking"?<><LoaderCircle className="spin" size={28}/>{t("plate.checking")}</>:
        support==="missing"?<>
          <RectangleEllipsis size={40}/>
          <h3>{t("plate.unsupported")}</h3>
          <p>{t("plate.explain")}</p>
        </>:<>
          <h3>{t("plate.checkError")}</h3>
          <p>{error}</p>
          <button className="outline" disabled={busy} onClick={()=>retry(n=>n+1)}><RotateCcw size={16}/>{t("plate.retry")}</button>
        </>}
    </div>:
    <div className="plateBody">
      <div className="platePanel">
        <h3>{t("plate.backgrounds")}</h3>
        <input ref={file} type="file" hidden accept="image/png,image/jpeg" onChange={e=>{
          const image=e.target.files?.[0]
          e.target.value=""
          if(image)void add(image)
        }}/>
        <button className="plateUpload" disabled={locked} onClick={()=>file.current?.click()}>
          <Upload size={24}/><strong>{t("plate.upload")}<small>{t("plate.formats")}</small></strong>
        </button>
        <div className="plateList" role="group" aria-label={t("plate.backgrounds")}>
          {choices.map((item,i)=><button key={i} disabled={locked} aria-pressed={item.background===draft.background}
            onClick={()=>choose(item)}><img src={artwork(item)} alt=""/><strong>{item.background==="texas"?t("plate.texas"):item.name}</strong></button>)}
        </div>
      </div>
      <div className="platePanel">
        <h3>{t("plate.title")}<span><Eye size={19}/>{t("plate.preview")}</span></h3>
        <div className="plateStudio">
        <div className="plateStage">
          <div className="plateFace">
            <img src={artwork(draft)} alt=""/>
            <LetterBox geometry={geometry} locked={locked} change={change}>
            <input ref={editor} aria-label={t("plate.lettering")} title={t("plate.limit")} autoComplete="off" spellCheck={false}
              value={draft.text} disabled={locked} maxLength={8}
              style={{width:geometry.width/10.24+"cqw",transform:`translate(-50%,-50%) scale(${geometry.sx},${geometry.sy})`}}
              onKeyDown={e=>{if(e.key==="Enter")e.currentTarget.blur()}}
              onChange={e=>{
                const input=e.currentTarget
                const caret=lettering(input.value.slice(0,input.selectionStart??0)).length
                input.value=lettering(input.value)
                input.setSelectionRange(caret,caret)
                setDraft({...draft,text:input.value,layout:layout(input.value,draft.layout).value})
                setError("")
              }}/>
            </LetterBox>
          </div>
          <button disabled={locked} onClick={()=>editor.current?.focus()}>
            <Pencil size={16}/>{t("plate.hint")}</button>
        </div>
        <LayoutControls geometry={geometry} locked={locked} change={change}/>
        </div>
      </div>
    </div>}
  </div>
  return {editorView,actions,pending,dirty,support,change:dirty?(restore?null:draft):undefined}
}
