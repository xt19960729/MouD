import type {ViewerTarget} from '../shared/model'

export function openViewer(request:ViewerTarget){
  void window.tide.viewer(request).catch(error=>window.dispatchEvent(new CustomEvent('tide-notice',{detail:String(error)})))
}

// The address bar accepts bare sites and local dev ports. Chat links must
// be explicit URLs or resolve to a file in this particular conversation.
export function webAddress(value:string){
  const text=value.trim()
  if(!text||text.length>8192||/[\\\r\n\t]/.test(text))return
  const raw=/^https?:\/\//i.test(text)?text:
    /^(?:localhost|127(?:\.\d+){3}|0\.0\.0\.0|\[::1\])(?::\d+)?(?:[/?#]|$)/i.test(text)?'http://'+text:
    /^[^:/\s]+\.[^:/\s]+(?::\d+)?(?:[/?#]|$)/.test(text)?'https://'+text:''
  if(!raw)return
  try{
    const url=new URL(raw)
    const h=url.hostname.replace(/\.+$/,'')
    if(!url.username&&!url.password&&h&&!h.endsWith('.localhost')&&!['tauri','ipc'].includes(h))return url.href
  }catch{}
}

export function linkTarget(href:string,project:string):ViewerTarget|undefined{
  if(/^https?:\/\//i.test(href)){
    const url=webAddress(href)
    if(url)return {kind:'web',url}
    return
  }
  if(!project||!href||href.startsWith('//'))return
  let path:string
  try{path=decodeURIComponent(href.split(/[?#]/,1)[0]).replace(/\\/g,'/')}catch{return}
  const prefix=project.replace(/\\/g,'/').replace(/\/+$/,'')+'/'
  path=path.replace(/^file:\/\/\/(?=[a-z]:\/)/i,'').replace(/^\/(?=[a-z]:\/)/i,'')
  if(path.toLowerCase().startsWith(prefix.toLowerCase()))path=path.slice(prefix.length)
  else path=path.replace(/^\.\//,'')
  path=path.replace(/:\d+(?::\d+)?$/,'')
  if(!path||path.includes(':')||path.split('/').some(part=>!part||part==='.'||part==='..'))return
  return {kind:'file',project,relative:path}
}
