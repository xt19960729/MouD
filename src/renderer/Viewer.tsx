import {useEffect,useRef,useState} from 'react'
import {ArrowLeft,ArrowRight,CodeXml,Globe,Minus,Plus,RefreshCw,ShieldCheck} from 'lucide-react'
import Markdown from 'react-markdown'
import remarkGfm from 'remark-gfm'
import type {FileView,ViewerCommand,ViewerInfo,ViewerStatus} from '../shared/model'
import {CopyButton} from './ChatActions'
import {webAddress} from './previewLinks'

function Pdf({data,scale}:{data:string;scale:number}){
  const canvas=useRef<HTMLCanvasElement>(null)
  const [page,turn]=useState(1)
  const [total,count]=useState(0)
  const [error,fail]=useState('')
  const [doc,loaded]=useState<import('pdfjs-dist').PDFDocumentProxy>()
  useEffect(()=>{
    let live=true,task:import('pdfjs-dist').PDFDocumentLoadingTask|undefined
    void (async()=>{
      const [pdf,worker]=await Promise.all([import('pdfjs-dist'),import('pdfjs-dist/build/pdf.worker.min.mjs?url')])
      if(!live)return
      pdf.GlobalWorkerOptions.workerSrc=worker.default
      const binary=atob(data), bytes=new Uint8Array(binary.length)
      for(let i=0;i<binary.length;i++)bytes[i]=binary.charCodeAt(i)
      task=pdf.getDocument({data:bytes,isEvalSupported:false,useWasm:false,disableFontFace:true,maxImageSize:20000000})
      const pdfDoc=await task.promise
      if(live){count(pdfDoc.numPages);loaded(pdfDoc)}
    })().catch(()=>{if(live)fail('无法打开 PDF，请检查文件是否加密或损坏。')})
    return ()=>{live=false;void task?.destroy()}
  },[data])
  useEffect(()=>{
    if(!doc)return
    let live=true,draw:import('pdfjs-dist').RenderTask|undefined
    fail('')
    void doc.getPage(page).then(async p=>{
      const c=canvas.current
      if(!live||!c)return
      const base=p.getViewport({scale:1})
      const factor=Math.min(scale*devicePixelRatio*1.2,6144/Math.max(base.width,base.height),Math.sqrt(16000000/(base.width*base.height)))
      const viewport=p.getViewport({scale:factor})
      c.width=Math.ceil(viewport.width);c.height=Math.ceil(viewport.height)
      c.style.width=Math.ceil(base.width*scale*1.2)+'px'
      draw=p.render({canvas:c,viewport})
      await draw.promise
      p.cleanup()
    }).catch(()=>{if(live)fail('此页渲染失败。')})
    return ()=>{live=false;draw?.cancel()}
  },[doc,page,scale])
  return <div className="pdf-document">
    <div><button aria-label="上一页" disabled={page<=1} onClick={()=>turn(page-1)}><ArrowLeft/></button>
      {total?page+' / '+total:'PDF'}
      <button aria-label="下一页" disabled={page>=total} onClick={()=>turn(page+1)}><ArrowRight/></button></div>
    {error?<p role="alert">{error}</p>:<div key={page}><canvas ref={canvas}/></div>}
  </div>
}
function DocumentBody({file,scale,markdown,source}:{file:FileView;scale:number;markdown:boolean;source:boolean}){
  if(file.kind==='pdf')return <Pdf data={file.data} scale={scale}/>
  if(file.kind==='image')return <div className="image-document"><img src={file.data} style={{width:scale*100+'%'}} alt="图片预览"/></div>
  if(file.kind!=='text')return <p>暂不支持此文件类型或超过预览上限。</p>
  return <div className="text-document" style={{fontSize:scale*15}}>
    {file.clipped&&<p>仅显示前 2 MiB。</p>}
    {markdown&&!source?<div className="markdown"><Markdown remarkPlugins={[remarkGfm]} components={{
      img:({alt})=><span>{alt||'图片'}</span>,a:({children,href})=><span>{children} {href}</span>
    }}>{file.data}</Markdown></div>:<pre>{file.data||'（空文件）'}</pre>}
  </div>
}

export default function Viewer({info}:{info:ViewerInfo}){
  const remote=info.kind==='web',html=info.kind==='html'
  const markdown=!remote&&/\.(md|markdown)$/i.test(info.name)
  const viewport=useRef<HTMLDivElement>(null)
  const field=useRef<HTMLInputElement>(null)
  const [typed,type]=useState(info.url)
  const [url,navigate]=useState(info.url)
  const [error,fail]=useState('')
  const [revision,refresh]=useState(0)
  const [source,toggle]=useState(false)
  const [scripts,allow]=useState(false)
  const [status,update]=useState<ViewerStatus>()
  const [scale,zoom]=useState(1)
  const [file,read]=useState<FileView>()
  const native=remote?!!url:html&&!source
  const command=async(action:ViewerCommand)=>{
    try{const result=await window.tide.viewerControl(action);update(result);return result}
    catch(e){fail(String(e))}
  }
  function bounds(){
    const r=viewport.current!.getBoundingClientRect()
    const px=(v:number)=>Math.round(v*devicePixelRatio)
    return {width:px(r.width),top:px(r.top),height:px(r.height)}
  }
  useEffect(()=>{
    if(remote||native)return
    let live=true
    read(undefined);fail('')
    void window.tide.viewerRead().then(v=>{if(live)read(v)},e=>{if(live)fail(String(e))})
    return ()=>{live=false}
  },[revision,native,remote])
  useEffect(()=>{
    if(!native||!viewport.current)return
    let active=true,polling=false,timer=0
    const observer=new ResizeObserver(()=>{if(active)void command({op:'bounds',bounds:bounds()})})
    fail('')
    void (async()=>{
      const result=await command({op:'show',bounds:bounds(),scripts,url})
      if(!active||!result)return
      observer.observe(viewport.current!)
      await command({op:'zoom',factor:scale})
      if(!active||!remote)return
      timer=window.setInterval(async()=>{
        if(!active||polling||document.hidden)return
        polling=true
        try{
          const s=await window.tide.viewerControl({op:'status'})
          if(!active)return
          update(s)
          if(s.url&&document.activeElement!==field.current)type(s.url)
        }catch(e){if(active)fail(String(e))}finally{polling=false}
      },600)
    })()
    return ()=>{active=false;observer.disconnect();clearInterval(timer)}
  },[native,url,revision,scripts,remote])
  function setZoom(n:number){
    const next=Math.max(.5,Math.min(3,Math.round(n*10)/10))
    zoom(next);if(native)void command({op:'zoom',factor:next})
  }
  function visit(){
    const next=webAddress(typed)
    if(!next){fail('请输入 HTTP(S) 地址或 localhost:端口。');return}
    fail('');field.current?.blur();type(next);navigate(next);refresh(v=>v+1)
  }
  useEffect(()=>{
    const key=(e:KeyboardEvent)=>{
      if(remote&&e.ctrlKey&&e.key==='l'){e.preventDefault();field.current?.select()}
    }
    window.addEventListener('keydown',key);return ()=>window.removeEventListener('keydown',key)
  },[remote])
  return <div className="tide-viewer">
    <div className="viewer-bar">
      {remote&&<>
        <button title="后退" disabled={!status?.back} onClick={()=>void command({op:'back'})}><ArrowLeft/></button>
        <button title="前进" disabled={!status?.forward} onClick={()=>void command({op:'forward'})}><ArrowRight/></button>
      </>}
      <button title="刷新" disabled={remote&&!url} onClick={()=>{fail('');if(remote&&status?.url)void command({op:'reload'});else refresh(v=>v+1)}}><RefreshCw className={status?.loading&&remote?'spin':''}/></button>
      {remote?<form onSubmit={e=>{e.preventDefault();visit()}}>
        <Globe/><input ref={field} autoFocus={!url} value={typed} maxLength={8192} onFocus={e=>e.currentTarget.select()} onChange={e=>{type(e.target.value);fail('')}} aria-label="网址" placeholder="输入网址或 localhost:端口"/>
        <button type="submit" title="打开网址"><ArrowRight/></button>
      </form>:<strong title={info.name}>{info.name}</strong>}
      {remote&&<CopyButton text={status?.url||typed} label="复制网址"/>}
      {(html||markdown)&&<button aria-pressed={source} onClick={async()=>{
        if(native&&!await command({op:'hide'}))return
        fail('');toggle(!source)
      }}><CodeXml/>{source?'预览':'源码'}</button>}
      {html&&!source&&<button title="仅为可信页面启用脚本。外部网络资源仍受限。" aria-pressed={scripts} onClick={()=>allow(!scripts)}>{scripts?'关闭脚本':'启用脚本'}</button>}
      <button title="缩小" onClick={()=>setZoom(scale-.1)}><Minus/></button>
      <button title="重置缩放" onClick={()=>setZoom(1)}>{Math.round(scale*100)}%</button>
      <button title="放大" onClick={()=>setZoom(scale+.1)}><Plus/></button>
    </div>
    {error&&<div className="viewer-error" role="alert">{error}<button onClick={()=>fail('')}>关闭</button></div>}
    <div className="viewer-surface" ref={viewport}>
      {remote?!url&&<div className="viewer-intro"><Globe/><h1>Tide 浏览器</h1>
        <p>在上方输入网址，或打开正在运行的本地开发服务。</p>
        <p><ShieldCheck/>网页与聊天隔离，不会自动发送给智能体。</p>
      </div>:native?null:file?<DocumentBody key={revision} file={file} scale={scale} markdown={markdown} source={source}/>:!error&&<p>正在读取…</p>}
    </div>
    <div className="viewer-foot"><ShieldCheck/>{remote?'独立网页环境 · 已限制弹窗、下载与设备权限':html?(scripts?'已允许本页脚本 · 仅对可信内容启用':'静态预览 · 脚本默认关闭 · 支持项目内样式与图片'):'本地只读预览 · 不上传文件'}</div>
  </div>
}
