import { memo, useEffect, useRef, useState } from 'react'
import { FileText, Image, X } from 'lucide-react'
import type {Attachment} from '../shared/model'
import {prepareFile, validateFiles, type DraftFile} from './files'

export function useFiles(key:string,toast:(s:string)=>void){
  const [drafts,setDrafts]=useState<Record<string,DraftFile[]>>({})
  const [reading,setReading]=useState('')
  const busy=useRef(false)
  const files=drafts[key]??[]
  const picker=useRef<HTMLInputElement>(null)
  const update=(next:DraftFile[],target=key)=>setDrafts(prev=>({...prev,[target]:next}))
  async function add(incoming:File[]){
    if(!incoming.length)return
    if(busy.current){toast('正在处理上批附件，请稍候');return}
    if(incoming.length+files.length>8){toast('每次最多添加 8 个附件');return}
    busy.current=true
    const next=[...files];const errors=[]
    try{
      for(const file of incoming){
        setReading(file.name)
        try{
          const item=await prepareFile(file)
          if(next.some(f=>f.name===item.name&&f.data===item.data))throw Error('已添加该文件')
          validateFiles([...next,item]);next.push(item)
        }catch(err){errors.push(file.name+'：'+(err instanceof Error?err.message:'无法读取文件'))}
      }
      update(next)
      if(errors.length)toast(errors[0]+(errors.length>1?`（共 ${errors.length} 项未添加）`:''))
    }finally{busy.current=false;setReading('')}
  }
  return {files,reading,picker,add,remove:(id:string)=>update(files.filter(f=>f.id!==id)),clear:(target=key)=>update([],target)}
}
function size(n:number){return n<1024?n+' B':n<1048576?Math.ceil(n/1024)+' KB':(n/1048576).toFixed(1)+' MB'}
type Item=Attachment|DraftFile
function kind(f:Item){
  if(f.mime!=='text/plain')return /\.gif$/i.test(f.name)?'静态首帧':'图片'
  return /\.(pdf|docx|xlsx|pptx)$/i.test(f.name)?'提取文字':'文本'
}
function Preview({file,close}:{file:Item;close:()=>void}){
  const ref=useRef<HTMLDialogElement>(null)
  const [body,setBody]=useState('data' in file?file.data:'')
  const [error,setError]=useState('')
  useEffect(()=>{
    ref.current?.showModal()
    if(!('data' in file))void window.tide.attachment(file.id).then(setBody,e=>setError(String(e)))
  },[file])
  return <dialog className="file-preview" ref={ref} onCancel={close} onClick={e=>{if(e.target===e.currentTarget)close()}}>
    <section><header><strong>{file.name}</strong><small>{kind(file)} · {size(file.size)}</small><button aria-label="关闭预览" onClick={close}><X/></button></header>
      {error?<p>{error}</p>:!body?<p>正在读取…</p>:file.mime==='text/plain'?<pre>{body}</pre>:<img src={`data:${file.mime};base64,${body}`} alt={file.name}/>}
    </section>
  </dialog>
}
export const FileList=memo(function FileList({files,remove,locked}:{files:Item[];remove?:(id:string)=>void;locked?:boolean}){
  const [selected,select]=useState<Item>()
  if(!files?.length)return null
  return <div className="file-list">
    {files.map(file=><div key={file.id} className="file-card">
      <button className="file-open" title={'预览 '+file.name} onClick={()=>select(file)}>
        {file.mime==='text/plain'?<FileText/>:'data' in file?<img draggable={false} alt="" src={`data:${file.mime};base64,${file.data}`}/>:<Image/>}
        <span><strong>{file.name}</strong><small>{kind(file)} · {size(file.size)}</small></span>
      </button>
      {remove&&<button className="file-remove" disabled={locked} aria-label={'移除 '+file.name} title="移除附件" onClick={()=>remove(file.id)}><X/></button>}
    </div>)}
    {selected&&<Preview file={selected} close={()=>select(undefined)}/>}
  </div>
})
