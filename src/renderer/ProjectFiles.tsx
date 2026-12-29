import {useEffect, useState} from 'react'
import {Eye, ArrowUp, AtSign, ChevronRight, FileText, Folder, FolderOpen, RefreshCw} from 'lucide-react'
import type {FileView, ProjectFile} from '../shared/model'
import {openViewer} from './previewLinks'
import {CopyButton} from './ChatActions'

function useView(project:string,path:string|null,revision:number){
  const [result,set]=useState<{path:string;view?:FileView;error?:string;revision:number}>()
  useEffect(()=>{
    if(path===null)return
    let current=true
    window.tide.browse(project,path).then(
      view=>{if(current)set({path,view,revision})},
      error=>{if(current)set({path,error:String(error),revision})}
    )
    return ()=>{current=false}
  },[project,path,revision])
  return result?.path===path&&result.revision===revision?result:undefined
}
function size(bytes:number){
  return bytes<1024?bytes+' B':bytes<1048576?Math.ceil(bytes/1024)+' KB':(bytes/1048576).toFixed(1)+' MB'
}
function Preview({view,error,path}:{view?:FileView;error?:string;path:string}){
  if(error)return <p role="alert">{error}</p>
  if(!view)return <p>正在读取…</p>
  if(/\.pdf$/i.test(path))return <p>点击上方「打开预览」查看 PDF，支持翻页、缩放，最大 16 MiB。</p>
  if(view.kind==='image')return <img src={view.data} alt="项目图片预览"/>
  if(view.kind==='text')return <>{view.clipped&&<small>仅预览前 256 KB</small>}<pre>{view.data||'（空文件）'}</pre></>
  return <p>暂不支持预览此格式或文件过大，仍可复制或引用路径。</p>
}
export function ProjectFiles({project,insert}:{project:string;insert:(path:string)=>void}){
  const [folder,go]=useState('')
  const [query,filter]=useState('')
  const [recent,sort]=useState(false)
  const [name,select]=useState('')
  const [revision,reload]=useState(0)
  const listing=useView(project,folder,revision)
  const dir=listing?.view?.kind==='directory'?listing.view:undefined
  const path=(item:string)=>folder?folder+'/'+item:item
  const entries=(dir?.entries??[]).filter(f=>f.name.toLowerCase().includes(query.trim().toLowerCase()))
  const byName=(a:ProjectFile,b:ProjectFile)=>Number(b.folder)-Number(a.folder)||a.name.localeCompare(b.name,'zh-CN',{numeric:true})
  entries.sort((a,b)=>(recent?b.modified-a.modified:0)||byName(a,b))
  const file=entries.find(f=>f.name===name&&!f.folder)
  const relative=file?path(file.name):null
  const preview=useView(project,relative,revision)
  const navigate=(next:string)=>{go(next);select('');filter('')}
  const parts=folder?folder.split('/'):[]
  return <div className="file-browser">
    <div className="file-crumbs">
      <button title="上一级" disabled={!folder} onClick={()=>navigate(parts.slice(0,-1).join('/'))}><ArrowUp/></button>
      <div><button title={project} onClick={()=>navigate('')}><FolderOpen/>{project.split(/[\\/]/).at(-1)}</button>
        {parts.map((part,i)=><button key={i} onClick={()=>navigate(parts.slice(0,i+1).join('/'))}><ChevronRight/>{part}</button>)}
      </div>
      <button title="刷新目录和预览" onClick={()=>reload(n=>n+1)}><RefreshCw/></button>
    </div>
    <div className="file-columns">
      <div className="file-index">
        <div><input data-initial-focus aria-label="筛选当前目录" placeholder="筛选当前目录" value={query}
          onChange={e=>{filter(e.target.value);select('')}} onKeyDown={e=>{if(e.key==='Enter'&&!e.nativeEvent.isComposing&&entries.length){
            entries[0].folder?navigate(path(entries[0].name)):select(entries[0].name)
          }}}/>
          <select aria-label="文件排序" value={recent?'time':'name'} onChange={e=>sort(e.target.value==='time')}>
            <option value="name">名称</option><option value="time">最近修改</option>
          </select>
        </div>
        <div className="file-entries" key={folder+':'+query+':'+recent}>
          {!dir?<p>{listing?.error??(listing?'目录已变更，请返回上一级。':'正在读取…')}</p>:<>
            {dir.limited&&<p>目录过大，仅列出前 2000 项。</p>}
            {!entries.length&&<p>{query?'没有匹配的文件或目录':'此目录没有可显示的文件'}</p>}
            {entries.map(f=><button key={f.name} title={f.name} aria-pressed={f===file}
              onClick={()=>f.folder?navigate(path(f.name)):select(f.name)}>
              {f.folder?<Folder/>:<FileText/>}<span>{f.name}</span>
              <small>{recent&&f.modified?new Date(f.modified).toLocaleDateString('zh-CN',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit'}):f.folder?<ChevronRight/>:size(f.size)}</small>
            </button>)}
          </>}
        </div>
      </div>
      <div className="file-reader">
        {file&&relative?<><div className="file-details"><strong title={relative}>{file.name}</strong><small>{size(file.size)}</small>
          {preview?.view&&preview.view.kind!=='directory'&&(preview.view.kind!=='unsupported'||/\.pdf$/i.test(relative))&&<button className="preview-code" title="在 Tide 独立窗口查看" onClick={()=>openViewer({kind:'file',project,relative})}><Eye/>打开预览</button>}
          <CopyButton key={relative} text={relative} label="复制相对路径"/></div>
          <div className="file-body" key={relative}><Preview path={relative} {...preview}/></div>
          <div className="file-actions"><small>{file.modified?new Date(file.modified).toLocaleString('zh-CN'):''}</small>
            <button className="new" title="只插入路径，不发送文件内容" disabled={!preview?.view||preview.view.kind==='directory'} onClick={()=>insert(relative)}><AtSign/>引用路径</button>
          </div></>:<div className="file-placeholder"><FileText/><strong>选择文件查看内容</strong>
          <p>预览仅在本机进行。引用路径会插入聊天草稿，不会自动发送。</p></div>}
      </div>
    </div>
  </div>
}
