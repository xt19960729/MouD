import type {Bridge, State, Message, FileView, Preview, ViewerInfo, ViewerStatus} from '../shared/model'

declare global {
  interface Window {
    __TAURI__: {
      core: {invoke: <T=void>(name:string, args?:unknown) => Promise<T>}
      event: {listen: <T>(event:string, fn:(event:{payload: T})=>void) => Promise<()=>void>}
    }
    tideChat?:string
    tideNotice?:string
    tideViewer?:ViewerInfo
    tide: Bridge
  }
}
const {event,core}=window.__TAURI__
window.tide={
  viewer:request=>core.invoke('open_viewer',{request}),
  viewerRead:()=>core.invoke<FileView>('viewer_read'),
  viewerControl:action=>core.invoke<ViewerStatus>('viewer_control',{action}),
  previewChange:(project,key,index)=>core.invoke<Preview>("preview_change",{project,key,index}),
  browse:(project,relative)=>core.invoke<FileView>('browse_project',{project,relative}),
  exportText:(text,code)=>core.invoke<boolean>('export_text',{text,code}),
  act: action=>core.invoke('act',{action}),
  attachment:id=>core.invoke<string>('attachment',{id}),
  references:()=>core.invoke<string[]>('references'),
  subscribe(cb){
    let current:State|undefined
    let maximized=false
    const listeners=Promise.all([
      event.listen("notice-open",()=>window.dispatchEvent(new Event("tide-open"))),
      ...(window.tideChat?[event.listen<boolean>('chat-maximized',({payload})=>{
        maximized=payload
        if(current){current={...current,maximized};cb(current)}
      })]:[]),
      event.listen<State>('state',({payload})=>{current=window.tideChat?{...payload,maximized}:payload;cb(current)}),
      event.listen<[string,number,Message,string]>('reply',({payload:[id,index,reply,status]})=>{
        if(!current?.runs?.[id])return
        const chat=current.chats.find(c=>c.id===id)
        const last=chat?.messages[index]
        if(!chat||!last?.pending||last.progress.started!==reply.progress.started)return
        const messages=chat.messages.slice();messages[index]=reply
        current={...current,runs:{...current.runs,[id]:{status}},chats:current.chats.map(c=>c===chat?{...chat,messages}:c)}
        cb(current)
      })
    ])
    void listeners.then(()=>window.tide.act({type:'state'}))
    return ()=>{void listeners.then(list=>list.forEach(off=>off()))}
  }
}
