import type {Bridge, State, Message} from '../shared/model'

declare global {
  interface Window {
    __TAURI__: {
      core: {invoke: <T=void>(name:string, args?:unknown) => Promise<T>}
      event: {listen: <T>(event:string, fn:(event:{payload: T})=>void) => Promise<()=>void>}
    }
    tide: Bridge
  }
}
const {event,core}=window.__TAURI__
window.tide={
  act: action=>core.invoke('act',{action}),
  attachment:id=>core.invoke<string>('attachment',{id}),
  references:()=>core.invoke<string[]>('references'),
  subscribe(cb){
    let current:State|undefined
    const listeners=Promise.all([
      event.listen<State>('state',({payload})=>{current=payload;cb(current)}),
      event.listen<[string,number,Message,string]>('reply',({payload:[id,index,reply,status]})=>{
        if(!current||current.running!==id)return
        const chat=current.chats.find(c=>c.id===id)
        const last=chat?.messages[index]
        if(!chat||!last?.pending||last.progress.started!==reply.progress.started)return
        const messages=chat.messages.slice();messages[index]=reply
        current={...current,status,chats:current.chats.map(c=>c===chat?{...chat,messages}:c)}
        cb(current)
      })
    ])
    void listeners.then(()=>window.tide.act({type:'state'}))
    return ()=>{void listeners.then(list=>list.forEach(off=>off()))}
  }
}
