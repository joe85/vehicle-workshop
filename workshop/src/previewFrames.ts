export const views = [
  { view: "quarter", labelKey: "gallery.views.quarter" },
  { view: "front", labelKey: "gallery.views.front" },
  { view: "side", labelKey: "gallery.views.side" },
  { view: "rear", labelKey: "gallery.views.rear" },
] as const

export type Angle = typeof views[number]["view"]
export type Frames = Partial<Record<Angle, Blob | string>>

// The channel belongs to one render invocation. A CPU retry starts a fresh set.
export function receiveFrame(previous: Frames, message: ArrayBuffer): Frames {
  const bytes = new Uint8Array(message)
  const end = bytes.indexOf(10)
  if (end < 0 || end > 8) return previous
  const name = new TextDecoder().decode(bytes.subarray(0, end))
  if (name === "reset") return {}
  const angle = views.find(v => v.view === name)
  const signature = [137,80,78,71,13,10,26,10]
  if (!angle || !signature.every((byte,i) => bytes[end + 1 + i] === byte)) return previous
  return {...previous, [angle.view]: new Blob([bytes.subarray(end + 1)], {type: "image/png"})}
}

export function displayAngle(frames: Frames, preferred: Angle, chosen?: Angle) {
  if (chosen && frames[chosen]) return chosen
  if (frames[preferred]) return preferred
  return views.find(v => frames[v.view])?.view
}
