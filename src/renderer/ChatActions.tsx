import {useEffect, useRef, useState} from 'react'
import {Check, ChevronDown, Copy, Download, ShieldCheck, ShieldEllipsis, TriangleAlert} from 'lucide-react'
import type {Access, Message} from '../shared/model'
import {FileList} from './Attachments'

export function CopyButton({text, label='复制回复'}:{text:string; label?:string}) {
  const [result,setResult] = useState<'done'|'error'>()
  const timer = useRef<number>(0)
  useEffect(()=>()=>clearTimeout(timer.current),[])
  async function copy() {
    try {
      await navigator.clipboard.writeText(text)
      setResult('done')
    } catch {
      setResult('error')
    }
    clearTimeout(timer.current)
    timer.current = window.setTimeout(()=>setResult(undefined),1800)
  }
  const title = result==='done'?'已复制':result==='error'?'复制失败，请选中文字后按 Ctrl+C':label
  return <button className="copy" title={title} aria-label={title} onClick={copy}>
    {result==='done'?<Check className="chosen"/>:result==='error'?<TriangleAlert/>:<Copy/>}
  </button>
}

export function SaveButton({text,code=false}:{text:string;code?:boolean}) {
  const [busy,setBusy]=useState(false)
  const [saved,setSaved]=useState(false)
  const title=code?'代码另存为':'回复另存为'
  async function save(){
    setBusy(true)
    try {
      setSaved(await window.tide.exportText(text,code))
    } catch(error) {
      setSaved(false)
      window.dispatchEvent(new CustomEvent('tide-notice',{detail:String(error)}))
    } finally { setBusy(false) }
  }
  useEffect(()=>{
    if(!saved) return
    const timer=window.setTimeout(()=>setSaved(false),1800)
    return ()=>clearTimeout(timer)
  },[saved])
  return <button className="copy" title={title} aria-label={title} disabled={busy} onClick={save}>
    {saved?<Check className="chosen"/>:<Download/>}{!code&&(saved?'已保存':'另存为')}
  </button>
}

export function UserMessage({message}:{message:Pick<Message,'text'|'files'>}) {
  return <div className="sent">
    <div className="mine"><FileList files={message.files}/>{message.text}</div>
    {message.text && <CopyButton text={message.text} label="复制我的消息"/>}
  </div>
}

const modes = [
  {id:'read-only',name:'只读',detail:'可阅读和分析，不允许修改项目文件。'},
  {id:'workspace-write',name:'工作区读写',detail:'先检测目录写入，再允许新建、修改和删除文件。'}
] as const
type Props = {
  cwd:string; access:Access; locked:boolean; restricted:boolean; restrictedCodex?:boolean; open:boolean
  toggle:()=>void; choose:(mode:Access)=>void
}
export function AccessPicker({cwd,access,locked,restricted,restrictedCodex,open,toggle,choose}:Props) {
  const writable = access==='workspace-write'
  const name = writable&&restricted?'受限读写':writable?'工作区读写':'只读'
  const title = '工作区权限：'+name+(locked?' · 项目任务结束后可更改':'')
  return <div className="access" onClick={e=>e.stopPropagation()}>
    <button className={'trigger'+(writable?' writable':'')} aria-expanded={open} aria-label={title} title={title}
      disabled={locked} onClick={toggle}>
      {writable?<ShieldEllipsis/>:<ShieldCheck/>}<span>{name}</span><ChevronDown/>
    </button>
    {open && !locked && <div className="pop access-menu">
      <h3>工作区权限</h3><p className="access-path">{cwd}</p>
      {modes.map(mode=><button key={mode.id} disabled={restrictedCodex&&mode.id==='workspace-write'} aria-pressed={access===mode.id} onClick={()=>choose(mode.id)}>
        <span>{mode.name}<small>{mode.detail}</small></span>{access===mode.id && <Check className="chosen"/>}
      </button>)}
      <p>按项目保存，适用于此项目的所有对话和编排节点。不会自动批准提权。</p>
      {restricted && <p className="access-warning">Windows 限制了此进程，请从常规安装目录启动 Tide 后再使用 Codex 读写。</p>}
    </div>}
  </div>
}
