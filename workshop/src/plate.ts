import i18n from "./i18n"
export type Background={name:string,background:string}
export type Design=Background&{text:string,layout?:Layout}
export type PlateChange=Design&{texture:string}
export const texas={name:"Texas",background:"texas"}
export const artwork=({background}:Background)=>background==="texas"?"/texas.png":background

export function lettering(value:string){
  return value.toUpperCase().replace(/[^A-Z0-9 -]/g,"").slice(0,8)
}

function surface(){
  const canvas=document.createElement("canvas")
  canvas.width=1024
  canvas.height=512
  return canvas.getContext("2d")!
}

export async function upload(file:File):Promise<Background>{
  if(!["image/png","image/jpeg"].includes(file.type)||file.size>16*1024*1024)
    throw new Error(i18n.t("plate.fileError"))
  const image=await createImageBitmap(file)
  const ctx=surface()
  const scale=Math.max(1024/image.width,512/image.height)
  const w=image.width*scale,h=image.height*scale
  ctx.drawImage(image,(1024-w)/2,(512-h)/2,w,h)
  image.close()
  return {name:file.name,background:ctx.canvas.toDataURL()}
}

// Work in texture pixels. The inline editor uses the same metrics in container units.
const plateFont="700 232px Antonio"
export async function loadPlateFont(){
  const faces=await document.fonts.load(plateFont)
  if(!faces.length)throw new Error(i18n.t("plate.fontError"))
}

export type Layout={size:number,x:number,y:number}
export const original:Layout={size:100,x:0,y:4}
export const minSize=40,maxSize=180
const clamp=(n:number,min:number,max:number)=>Math.min(max,Math.max(min,Math.round(n)))

const measure=surface()
export function layout(text:string,requested:Layout=original){
  measure.font=plateFont
  measure.letterSpacing="10px"
  const width=text?Math.max(160,measure.measureText(text).width+28):720
  const size=clamp(requested.size,minSize,maxSize)
  const sy=size/100
  // Keep the original horizontal auto-fit for long strings at every size.
  const sx=Math.min(sy,890/(width-28))
  const w=width*sx,h=230*sy
  const maxX=Math.floor((480-w/2)/10.24)
  const maxY=Math.floor((236-h/2)/5.12)
  const x=clamp(requested.x,-maxX,maxX)
  const y=clamp(requested.y,-maxY,maxY)
  return {value:{size,x,y},maxX,maxY,width,w,h,sx,sy,cx:512+x*10.24,cy:256+Math.round(y*5.12)}
}

export function sameLayout(a:Layout=original,b:Layout=original){
  return a.size===b.size&&a.x===b.x&&a.y===b.y
}

export async function renderPlate(design:Design):Promise<PlateChange>{
  const img=new Image()
  img.src=artwork(design)
  await Promise.all([img.decode(),loadPlateFont()])
  const ctx=surface()
  // The vehicle uses an opaque trim material. Back transparent holes with charcoal.
  ctx.fillStyle="#141416"
  ctx.fillRect(0,0,1024,512)
  ctx.drawImage(img,0,0,1024,512)
  const {sx,sy,cx,cy,value}=layout(design.text,design.layout)
  ctx.translate(cx,cy)
  ctx.scale(sx,sy)
  ctx.font=measure.font
  ctx.letterSpacing=measure.letterSpacing
  ctx.textAlign="center"
  ctx.textBaseline="alphabetic"
  ctx.fillStyle="#080808"
  ctx.shadowColor="#0006"
  ctx.shadowBlur=5
  ctx.shadowOffsetY=4
  ctx.fillText(design.text,5,ctx.measureText("H").actualBoundingBoxAscent/2)
  return {...design,layout:value,texture:ctx.canvas.toDataURL()}
}
