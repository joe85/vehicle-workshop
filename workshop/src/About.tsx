import { useLayoutEffect, useRef, useState } from "react"
import { invoke } from "@tauri-apps/api/core"
import { CheckCircle2, Download, Github, LoaderCircle, RefreshCw, X } from "lucide-react"
import { useTranslation } from "react-i18next"
import { installedVersion, type useUpdates } from "./Updates"

type Props = {
  updates:ReturnType<typeof useUpdates>
  viewUpdates:()=>void
}

// Native dialogs target both backdrop clicks and empty padding at the dialog.
function outside(e:React.MouseEvent<HTMLDialogElement>) {
  if(e.target!==e.currentTarget)return false
  const {left,right,top,bottom}=e.currentTarget.getBoundingClientRect()
  return e.clientX<left || e.clientX>=right || e.clientY<top || e.clientY>=bottom
}

export function About({updates,viewUpdates}:Props) {
  const { t } = useTranslation()
  const dialog = useRef<HTMLDialogElement>(null)
  const pressedOutside = useRef(false)
  const [opened,setOpened] = useState(false)
  const [linkError,setLinkError] = useState("")
  const {result,checking,error,available,check} = updates
  useLayoutEffect(()=>{
    if(opened)dialog.current?.showModal()
  },[opened])
  return <>
    <footer className="workshopFooter">
      <button aria-haspopup="dialog" aria-label={available ? t("about.ariaLabelUpdate", { version: installedVersion }) : t("about.ariaLabel", { version: installedVersion })}
        title={available ? t("about.titleUpdate") : t("about.title")}
        onClick={()=>{setLinkError("");setOpened(true)}}>
        {t("nav.brand")} <span>{available&&<Download size={16} aria-hidden="true"/>}{installedVersion}</span>
      </button>
    </footer>
    {opened&&<dialog className="aboutDialog" ref={dialog} aria-label={t("about.title")} onClose={()=>setOpened(false)}
      onPointerDown={e=>{pressedOutside.current=outside(e)}}
      onClick={e=>{if(pressedOutside.current&&outside(e))e.currentTarget.close()}}>
      <header>
        <img src="/self-banner.png" alt="Joe85" width="2048" height="512"/>
        <button aria-label={t("about.closeAria")} onClick={()=>dialog.current?.close()}><X size={20}/></button>
      </header>
      <h3>{t("nav.brand")}</h3>
      <p className="aboutVersion">{t("about.version", { version: installedVersion.slice(1) })}</p>
      <div className={available?"aboutUpdates available":"aboutUpdates"}>
        <div role="status">
          {checking?<LoaderCircle className="spin"/>:available?<Download/>:
            result&&!error?<CheckCircle2/>:<RefreshCw/>}
          {checking?t("updates.checking"):available?t("updates.available", { version: available.version }):
            error?t("updates.error"):result?t("updates.latest"):t("about.workshopUpdates")}
        </div>
        {available?<button className="outline" onClick={()=>{
          dialog.current?.close()
          viewUpdates()
        }}>{t("about.viewUpdates")}</button>:
          <button className="outline" disabled={checking} onClick={check}>{error?t("about.tryAgain"):t("updates.checkButton")}</button>}
      </div>
      {error&&<div role="alert">{error}</div>}
      <div className="aboutContact">
        <p>{t("about.thanks")}</p>
        <a href="https://github.com/joe85/vehicle-workshop" onClick={e=>{
          e.preventDefault()
          setLinkError("")
          void invoke("open_repository").catch(e=>setLinkError(String(e)))
        }}><Github size={22}/>github.com/joe85/vehicle-workshop</a>
        {linkError&&<div role="alert">{linkError}</div>}
      </div>
    </dialog>}
  </>
}
