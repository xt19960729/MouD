import './bridge'
import { lazy, Suspense, memo, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import Markdown, {type Components} from 'react-markdown'
import remarkGfm from 'remark-gfm'
import {
  Globe, Eye, ChartNoAxesCombined, FileDiff, ListPlus, Workflow, PanelsTopLeft, ArrowUp, ArrowDown, Forward, AtSign, Paperclip, Bug, Check, ChevronDown, CodeXml, Copy, FlaskConical,
  Folder, FolderOpen, FolderPlus, Files, MessageSquare, Minus, PanelLeft, PencilLine,
  RefreshCw, RotateCcw, Search, Settings2, Square, SquarePen, X
} from 'lucide-react'
import { availableFlow, names, runtimeSource, selectable, type Agent, type State, type Chat, type Action, type Selection, type Tool, type Mode } from '../shared/model'
import { RuntimePicker, RuntimeSettings, runtimeLabel } from './RuntimePicker'
import { contextNames, localStep, type ContextMode, type Project } from '../shared/model'
import logo from '../../resources/mark.svg'
import { AgentIcon, Wave } from './Art'
import { ProjectList, type SidebarMenu } from './ProjectList'
import { ChatSearch, type Location } from './ChatSearch'
import { ProjectFiles } from './ProjectFiles'
import { Studio } from './Studio'
import { ModelPicker, type ChoicePanel } from './ModelPicker'
import { AccessPicker, CopyButton, SaveButton, UserMessage } from './ChatActions'
import { Timeline } from './Timeline'
import { FileList, useFiles } from './Attachments'
import { RunTrace, needsReview } from './RunTrace'
import './style.css'
import './run.css'
import './workspace.css'
import './activity.css'
import './viewer.css'
import {openViewer,linkTarget} from './previewLinks'
const Viewer=lazy(()=>import('./Viewer'))
import {Activity,Notice,Queue} from './Activity'


const pinned=window.tideChat
const prompts = [
  { icon: FolderOpen, label:'了解项目', text:'请阅读当前项目，介绍它的用途、技术栈、目录结构和启动方式。' },
  { icon: CodeXml, label:'审查代码', text:'请审查当前项目的代码，优先列出可能的逻辑错误，并标注涉及的文件和改进建议。' },
  { icon: Bug, label:'分析报错', text:'请帮我定位下面这个报错的原因，并给出解决步骤：\n' },
  { icon: FlaskConical, label:'设计测试', text:'请分析当前项目的核心流程，设计一组包含正常路径和边界情况的测试用例。' }
]
function basename(path: string) { return path.split(/[\\/]/).pop() || path }
function Modal({title, close, children}: {title: string; close: () => void; children: ReactNode}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    ref.current?.showModal()
    ref.current?.querySelector<HTMLElement>('[data-initial-focus]')?.focus()
  }, [])
  return <dialog ref={ref} onCancel={close} onClick={e => { if (e.target === e.currentTarget) close() }}>
    <section><header><h2>{title}</h2><button aria-label="关闭弹窗" onClick={close}><X/></button></header>{children}</section>
  </dialog>
}
function RemoveProjectDialog({project,state,close,confirm}:{
  project:Project; state:State; close:()=>void; confirm:(purge:boolean,count:number)=>Promise<void>
}){
  const [purge,setPurge]=useState(false)
  const [saving,setSaving]=useState(false)
  const chats=state.chats.filter(c=>c.cwd.toLocaleLowerCase()===project.path.toLocaleLowerCase())
  const busy=chats.some(c=>state.runs?.[c.id])
  const deleting=purge&&chats.length>0
  return <Modal title="移除项目？" close={close}>
    <div className="remove-project-dialog">
      <strong>{project.name}</strong><p>{project.path}</p>
      <p>移除项目会清除该项目的 Tide 记忆，不会删除磁盘上的文件夹或源文件。</p>
      {busy?<p role="alert">此项目有任务正在运行，请先停止或等待完成。</p>:chats.length>0&&<>
        <label><input type="checkbox" checked={purge} onChange={e=>setPurge(e.target.checked)}/>
          同时删除此项目的 {chats.length} 条对话和附件副本</label>
        {deleting?<p role="alert">删除后无法在 Tide 中恢复这些对话。</p>:<p>默认保留历史。重新添加同一个文件夹即可恢复对话。</p>}
      </>}
      <footer><button autoFocus onClick={close} disabled={saving}>取消</button>
        <button className="danger" disabled={busy||saving} onClick={()=>{setSaving(true);void confirm(deleting,chats.length)}}>
          {deleting?'移除并删除对话':'移除项目'}</button></footer>
    </div>
  </Modal>
}
const markdownParts=(project:string):Components => ({
  img: ({alt}) => <span>{alt}</span>,
  a: ({children,href}) => {
    const target=linkTarget(href??'',project)
    return target?<button className="preview-link" title={(target.kind==='web'?'在 Tide 浏览器打开：':'预览项目文件：')+href} onClick={()=>openViewer(target)}>{children}{target.kind==='web'?<Globe/>:<Eye/>}</button>:<span title={href}>{children} {href}</span>
  },
  pre: ({node,children}) => {
    const code=node?.children[0]
    if(code?.type!=='element'||code.tagName!=='code')return <pre>{children}</pre>
    const raw=code.children.map(c=>c.type==='text'?c.value:'').join('')
    const lang=String(code.properties.className??'').match(/language-([^,\s]+)/)?.[1]
    return <div className="snippet"><div>{lang||'代码'}<span>{/^(html?|html5)$/i.test(lang??'')&&<button className="preview-code" title="在 Tide 预览 HTML" onClick={()=>openViewer({kind:'html',text:raw})}><Eye/>预览</button>}<SaveButton text={raw} code/><CopyButton text={raw.replace(/\n$/,'')} label="复制代码"/></span></div><pre>{children}</pre></div>
  }
})
const Answer = memo(function Answer({text,project}:{text:string;project:string}) {
  return <Markdown remarkPlugins={[remarkGfm]} urlTransform={(url,key)=>key==='href'?url:''} components={markdownParts(project)}>{text}</Markdown>
})
function Conversation({chat, status, retry,handoff,act,busy,jump,inspect}: {inspect:(key:string)=>void;jump?:Location;act:(a:Action)=>Promise<boolean>;busy:boolean;handoff:(text:string)=>void; chat: Chat; status?: string; retry: (text: string) => void}) {
  const stages=chat.workflow?.stages
  const area = useRef<HTMLDivElement>(null)
  const stay = useRef(true)
  const [away,setAway]=useState(false)
  useLayoutEffect(() => {
    if (stay.current && area.current) area.current.scrollTop = area.current.scrollHeight
  }, [chat])
  useLayoutEffect(()=>{
    if(!jump)return
    const message=area.current?.querySelector('.messages')?.children[jump.message]
    if(!message)return
    stay.current=false
    // Let the node inspector expand, even when a background window has paused animation frames.
    const timer=window.setTimeout(()=>{
      const target=jump.node!==undefined?message.querySelector('.run-output')??message:message
      target.scrollIntoView({block:target.clientHeight>(area.current?.clientHeight??0)?'start':'center'})
      target.animate([{backgroundColor:'#7ee4cc33'},{backgroundColor:'transparent'}],{duration:1800})
      if(area.current){
        const t=area.current
        stay.current=t.scrollTop+t.clientHeight>=t.scrollHeight-90
        setAway(!stay.current)
      }
    },0)
    return ()=>window.clearTimeout(timer)
  },[jump])
  return <div className="thread-pane"><div className="scroll" ref={area} onScroll={({currentTarget:t}) => { stay.current = t.scrollTop + t.clientHeight > t.scrollHeight - 90; setAway(!stay.current) }}>
    <div className="messages">
      {chat.messages.map((m, i) => m.role === 'user' ? <UserMessage key={i} message={m}/> :
        <article key={i}>
          {chat.workflow ? <><RunTrace jump={jump?.message===i?jump:undefined} flow={chat.workflow} reply={m} id={chat.id} message={i} busy={busy} act={act}/>{m.text && <div className="author"><Check/>最终答复</div>}</> : <div className="author"><AgentIcon agent={m.agent ?? chat.agent} size={21}/>{names[m.agent ?? chat.agent]}</div>}
          {!chat.workflow && <Timeline m={m} status={status}/>}
          {m.text && <div className={'markdown'+(m.pending?' streaming':'')}><Answer text={m.text} project={chat.cwd}/></div>}
          {m.pending && !!chat.workflow && <div className="thinking"><i/>{status}</div>}
          {chat.reviews?.filter(r=>r.message===i&&(r.partial||r.changes.length>0)).map(r=><button key={r.key} className="review-link" onClick={()=>inspect(r.key)}><FileDiff/>{r.changes.length} 个文件变更 · {r.partial?'部分记录':'查看差异'}{r.changes.length>0&&r.changes.every(c=>c.restored)?' · 已回滚':''}</button>)}
          {m.error && <div className="error">{m.error}{i === chat.messages.length-1 && <button disabled={busy} onClick={() => retry(chat.messages[i-1].text)}><RotateCcw/>{stages?'重试未完成的节点':'重试'}</button>}</div>}
          {!m.pending && m.text && <div className="answer-buttons"><CopyButton text={m.text}/><SaveButton text={m.text}/>
            {!pinned&&!m.error&&<button title="把本轮问题及回答带入新对话" onClick={()=>handoff('请根据以下交接内容继续处理：\n\n原问题：'+chat.messages[i-1].text+'\n\n已有答复：\n'+m.text+'\n\n我的补充要求：')}><Forward/>交接</button>}
          </div>}
        </article>)}
    </div>
  </div>{away&&<button className="jump-end" onClick={()=>{stay.current=true;area.current?.scrollTo({top:area.current.scrollHeight})}}><ArrowDown/>回到最新</button>}</div>
}
function App() {
  const [studio,showStudio]=useState(false)
  const [visited,visit]=useState(false)
  const [designTarget,design]=useState<{id?:string}>({})
  const [s, setState] = useState<State>()
  const [snapshot,showSnapshot]=useState<string>()
  function inspect(key?:string){showSnapshot(key);setPanel('activity')}
  const [panel, setPanel] = useState<'activity'|'runs'|'handoff'|'files'|'search'|'settings'|'sidebar'|'picker'|'rename'|'delete'|'access'|'mode'|ChoicePanel|null>(null)
  const [menu, setMenu] = useState<SidebarMenu>()
  const [removing,setRemoving] = useState<Project>()
  const [transfer,quote]=useState('')
  const [jump,setJump] = useState<Location>()
  const [notice, setNotice] = useState('')
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const [compact, collapse] = useState(false)
  const [target, setTarget] = useState<Chat>()
  const input = useRef<HTMLTextAreaElement>(null)
  const timer = useRef<number>(0)
  const [dropping,drop]=useState(false)
  const [submitting,submit]=useState(false)
  const [draftContext,setDraftContext]=useState<{key:string;mode:ContextMode}>()
  const fileKey=s?.active??JSON.stringify([s?.cwd,s?.agent,s?.flow??null])
  const draftKey=fileKey
  const uploads=useFiles(fileKey,toast)
  const draft = drafts[draftKey] || ''
  const change = (text: string) => setDrafts(prev => ({...prev, [draftKey]:text}))
  function toast(text: string) {
    setNotice(text); clearTimeout(timer.current); timer.current = window.setTimeout(() => setNotice(''), 3400)
  }
  async function act(a: Action) {
    try { await window.tide.act(a); return true }
    catch (err) { toast(String(err).split('Error: ').at(-1)!); return false }
  }
  function clear() { setPanel(null); setMenu(undefined); setRemoving(undefined) }
  function openStudio(id?:string){ design({id}); clear(); showStudio(true); visit(true); void act({type:'studio'}) }
  function start(agent: Agent,flow?:string) {
    clear()
    if(!s?.cwd){void act({type:'pick'});return}
    showStudio(false); void act({type:'new', agent,flow}); requestAnimationFrame(() => input.current?.focus())
  }
  function open(id:string,location?:Location) {
    clear();showStudio(false);setJump(location)
    void act({type:'open',id}).then(ok=>{if(!ok)setJump(undefined)})
  }
  useEffect(()=>{
    if(jump&&s?.active===jump.id){
      const timer=window.setTimeout(()=>setJump(undefined),2000)
      return ()=>window.clearTimeout(timer)
    }
  },[jump,s?.active])
  async function send(text:string,retry=false) {
    if (!s || writeBlocked || (full&&!working) || paused || submitting || uploads.reading || (!text.trim()&&!uploads.files.length))return
    const files=retry?[]:uploads.files.map(({name,mime,data})=>({name,mime,data}))
    submit(true)
    try{
      if(await act({type:'send',queue:working,source:workflow?null:runtimeSource(currentTool),context:workflow?context:undefined,path:s.cwd,access,text,files,retry,id:s.active,agent:s.agent,flow:workflow?.id})&&!retry){change('');uploads.clear();setDraftContext(undefined)}
    }finally{submit(false)}
  }
  useEffect(() => {
    const show=(e:Event)=>toast((e as CustomEvent<string>).detail)
    window.addEventListener('tide-notice',show)
    return ()=>window.removeEventListener('tide-notice',show)
  },[])
  useEffect(() => {
    const activated=()=>{clear();showStudio(false)}
    window.addEventListener('tide-open',activated)
    const unsub = window.tide.subscribe(raw=>{
      const chat=pinned?raw.chats.find(c=>c.id===pinned):null
      setState(!pinned?raw:{...raw,active:pinned,cwd:chat?.cwd??'',agent:chat?.agent??raw.agent,flow:chat?.workflow?.id??null})
    }); return ()=>{unsub();window.removeEventListener('tide-open',activated)}
  }, [])
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {clear();drop(false)}
      if (!e.ctrlKey || document.querySelector('dialog')) return
      if (e.shiftKey&&e.key.toLowerCase()==='l'){e.preventDefault();openViewer({kind:'web',url:''});return}
      if (e.key === 'p' && s?.cwd && !studio && !submitting) { e.preventDefault(); clear(); setPanel('files') }
      if (pinned) return
      if (e.key === 'n' && s) { e.preventDefault(); start(s.agent) }
      if (e.key === 'k') { e.preventDefault(); clear(); setPanel('search') }
      if (e.key === 'b') { e.preventDefault(); clear(); collapse(v => !v) }
    }
    window.addEventListener('keydown', key); return () => window.removeEventListener('keydown',key)
  }, [s,studio,submitting])
  useLayoutEffect(() => {
    const t = input.current
    if (t) { t.style.height = '0'; t.style.height = Math.min(t.scrollHeight,155)+'px' }
  }, [draft, draftKey, s?.agent, studio])
  if (!s) return null
  const active = s.chats.find(c => c.id === s.active)
  const paused = needsReview(active?.messages.at(-1))
  const choice = active?.selection ?? s.preferences[s.agent] ?? {model:null, effort:null}
  const select = async (selection: Selection) => {
    if (await act({type:'select', id:s.active, agent:s.agent, selection})) {
      clear(); requestAnimationFrame(()=>input.current?.focus())
    }
  }
  const switchAgent = async (agent: Agent) => {
    if (!s.active) return
    if (await act({type:'switch', id:s.active, agent})) {
      clear(); requestAnimationFrame(()=>input.current?.focus())
    }
  }
  const availableFlows=s.library.flows.filter(f=>availableFlow(f,s.library.roles))
  const workflow=active?.workflow??availableFlows.find(f=>f.id===s.flow)
  const context=!active&&draftContext?.key===draftKey?draftContext.mode:workflow?.context_mode??'economy'
  async function reference(selected?:string[]){
    const field=input.current
    if(!field)return
    const from=field.selectionStart,to=field.selectionEnd
    try{
      const paths=selected??await window.tide.references()
      if(!paths.length||input.current!==field||field.value!==draft)return
      const refs=paths.map(path=>'@"'+path+'"').join(' ')+' '
      const next=draft.slice(0,from)+refs+draft.slice(to)
      if(next.length>50000){toast('超过消息长度限制');return}
      change(next);requestAnimationFrame(()=>{field.focus();field.setSelectionRange(from+refs.length,from+refs.length)})
    }catch(e){toast(String(e))}
  }
  async function forward(agent:Agent,flow?:string){
    if(!await act({type:'new',agent,flow}))return
    uploads.clear(JSON.stringify([s?.cwd,agent,flow??null]))
    setDrafts(prev=>({...prev,[JSON.stringify([s?.cwd,agent,flow??null])]:transfer}));quote('');clear();requestAnimationFrame(()=>{input.current?.focus();input.current?.setSelectionRange(transfer.length,transfer.length)})
  }
  const currentTool = s.tools.find(t=>t.id===s.agent)
  const hasAgent = !!workflow || !!currentTool?.path
  const runs=s.runs??{}
  const tasks=s.chats.filter(c=>runs[c.id])
  const runtimeProps = (tool:Tool) => ({
    tool, mode:s.modes[tool.id]??'auto',
    locked:submitting||tasks.some(c=>c.workflow?c.workflow.stages.some(stage=>!localStep(stage)&&stage.role.agent===tool.id):c.agent===tool.id),
    choose:async(mode:Mode)=>{
      if(mode!==s.modes[tool.id] && !await act({type:'mode',agent:tool.id,mode}))return
      if(panel==='mode'){clear();input.current?.focus()}
    }
  })
  const working=!!active&&!!runs[active.id]
  const full=tasks.length>=4
  const panelButton = <button title="切换侧栏 (Ctrl+B)" onClick={() => collapse(v=>!v)}><PanelLeft/></button>
  const pickFolder = <button className="folder" title={'添加或切换项目文件夹 · '+s.cwd} onClick={()=>act({type:'pick'})}><Folder/><span>{basename(s.cwd)||'添加项目'}</span><ChevronDown/></button>
  const currentProjectPath=s.cwd.toLocaleLowerCase()
  const access = s.projects.find(p=>p.path.toLocaleLowerCase()===currentProjectPath)?.access??'read-only'
  const restrictedCodex = !!s.restricted && (workflow
    ? ('stages' in workflow ? workflow.stages.some(n=>!localStep(n) && n.role.agent==='codex')
      : workflow.steps.some(n=>!localStep(n) && s.library.roles.some(r=>r.id===n.role&&r.agent==='codex')))
    : s.agent==='codex')
  const writeBlocked = restrictedCodex && access==='workspace-write'
  const projectBusy = submitting || tasks.some(c=>c.cwd.toLocaleLowerCase()===currentProjectPath)
  const agents = s.tools.filter(tool=>selectable(tool.id)).map(tool => <button key={tool.id} className={'agent '+(!studio && !workflow && s.agent===tool.id?'selected':'')}
      title={tool.path || '点击设置接入方式'} onClick={() => {
        if (!tool.path) {setPanel('settings');return}
        if (active && !studio && !workflow && tool.id !== s.agent) void switchAgent(tool.id)
        else if (tool.id === s.agent && !studio && !workflow) clear(); else start(tool.id)
      }}>
      <AgentIcon agent={tool.id}/>{names[tool.id]}
      <small>{runtimeLabel(tool)}</small>
      {tool.path && (!studio && !workflow && s.agent === tool.id ? <Check className="chosen"/> : <i className="dot" title="已检测到"/>)}
    </button>)
  const scan = async () => { if (await act({type:'scan'})) toast('已重新检测本机智能体') }
  const targets = <div className="pop picker targets">
    <h3>{active&&!studio?(workflow?'切换对话对象将新建对话':'切换当前对话的智能体'):'本机智能体'}<button title="重新检测" onClick={scan}><RefreshCw/></button></h3>{agents}
    <h3>已保存的编排<button title="设计编排" onClick={()=>openStudio()}><PencilLine/></button></h3>
    {availableFlows.map(f=><button key={f.id} title={panel==='sidebar'?'用「'+f.name+'」新建对话':f.name} className="agent" onClick={()=>panel==='picker'&&workflow?.id===f.id?clear():start(s.agent,f.id)}><Workflow/><span>{f.name}</span><small>{f.steps.length} 节点</small>{workflow?.id===f.id&&<Check className="chosen"/>}</button>)}
    {!availableFlows.length && <button className="agent" onClick={()=>openStudio()}><Workflow/>创建编排</button>}
  </div>
  return <div className={'app '+(compact||pinned?'compact':'')} onClick={() => {
    setPanel(p=>p==='sidebar'||p==='mode'||p==='access'||p==='picker'||p==='model'||p==='effort'?null:p)
    setMenu(undefined)
  }}>
    {!pinned && <aside hidden={compact}>
      <div className="brand" data-tauri-drag-region><img src={logo}/>Tide{panelButton}</div>
      <nav aria-label="工作台">
        <div className="quick-actions">
          <button className="new" onClick={()=>{if (!active) {change('');uploads.clear()} start(s.agent)}}><SquarePen/>新对话<kbd>Ctrl N</kbd></button>
          <button className="find" title="搜索对话 (Ctrl+K)" aria-label="搜索对话" onClick={()=>setPanel('search')}><Search/></button>
        </div>
        <div className="sidebar-switch">
          <button className="switch-target" aria-expanded={panel==='sidebar'} aria-label={'切换智能体或编排，当前：'+(workflow?.name??names[s.agent])}
            title={'选择智能体或已保存的编排 · '+(workflow?.name??names[s.agent])}
            onClick={e=>{e.stopPropagation();setMenu(undefined);setPanel(panel==='sidebar'?null:'sidebar')}}>
            {workflow?<Workflow/>:<AgentIcon agent={s.agent} size={18}/>}
            <span>{workflow?.name??names[s.agent]}</span>
            <small>{workflow?'编排':currentTool&&runtimeLabel(currentTool)}</small><ChevronDown/>
          </button>
          {panel==='sidebar' && targets}
        </div>
        <button className={'studio-link'+(studio?' selected':'')} onClick={()=>studio?showStudio(false):openStudio()}><Workflow/>智能体编排<small>{studio?'返回对话':'角色库'}</small></button>
      </nav>
      <ProjectList state={s} studio={studio} act={act} open={open} menu={menu}
        selectProject={async path=>{clear();if(await act({type:'project',path}))showStudio(false)}}
        removeProject={project=>{clear();setRemoving(project)}}
        setMenu={next=>{if(next)setPanel(null);setMenu(next)}} edit={(chat,action)=>{setTarget(chat);setPanel(action)}}/>
      <button className="settings" onClick={()=>setPanel('settings')}><Settings2/>设置<small>v0.9.1</small></button>
    </aside>}
    <main onDragOver={e=>{if(e.dataTransfer.types.includes('Files')){e.preventDefault();if(s.cwd&&!studio&&!submitting){e.dataTransfer.dropEffect='copy';drop(true)}}}}
      onDragLeave={e=>{if(!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget)))drop(false)}}
      onDrop={e=>{e.preventDefault();drop(false);if(s.cwd&&!studio&&!submitting)void uploads.add(Array.from(e.dataTransfer.files))}}>
      {dropping&&!studio&&<div className="drop-files"><Paperclip/>松开即可添加文件或图片</div>}
      <div className="titlebar" data-tauri-drag-region>
        {!pinned&&compact && <>{panelButton}<button title="新对话" onClick={()=>start(s.agent)}><SquarePen/></button></>}
        {studio || workflow ? <Workflow/> : <MessageSquare/>}<strong>{studio?'智能体编排':active?.title || workflow?.name || '新对话'}</strong>
        {pinned?<span className="pinned-path" title={s.cwd}>{basename(s.cwd)}</span>:pickFolder}
        {!studio&&s.cwd&&<button className="browse-files" title="项目文件 (Ctrl+P)" aria-label="浏览项目文件" disabled={submitting} onClick={()=>setPanel('files')}><Files/></button>}
        {!studio&&<button title="Tide 浏览器 (Ctrl+Shift+L)" aria-label="打开浏览器" onClick={()=>openViewer({kind:'web',url:''})}><Globe/></button>}
        {!studio&&s.cwd&&<button className="activity-entry" aria-label="项目动态" title="变更与回滚 · Token 用量 · 项目记忆" onClick={()=>inspect()}><ChartNoAxesCombined/><span>项目动态</span></button>}<b/>
        {!pinned&&tasks.length>0&&<button className="task-count" onClick={()=>setPanel('runs')}><i className="pulse"/>运行中 {tasks.length}/4</button>}
        {!pinned&&active&&!studio&&<button title="在独立窗口打开" onClick={()=>act({type:'popout',id:active.id})}><PanelsTopLeft/></button>}
        <div className="window"><button aria-label="最小化" onClick={()=>act({type:'minimize'})}><Minus/></button>
          <button aria-label="最大化" onClick={()=>act({type:'maximize'})}>{s.maximized?<Copy/>:<Square/>}</button>
          <button aria-label="关闭" onClick={()=>act({type:'close'})}><X/></button>
        </div>
      </div>
      {s.warning && <div className="error">{s.warning}</div>}
      {pinned&&!active&&<div className="empty">此对话已删除或所属项目已移除<button onClick={()=>act({type:'close'})}>关闭窗口</button></div>}
      {full&&!working&&!studio&&<div className="background">已有 4 个对话正在运行，请等待空位后再发送。</div>}
      {visited && <div className="studio-pane" hidden={!studio}><Studio target={designTarget} s={s} act={act} toast={toast} onChat={id=>start(s.agent,id)}/></div>}
      {!studio&&!pinned&&!s.cwd&&<div className="welcome no-project">
        <Wave/><h1>添加项目开始对话</h1>
        <button className="new" onClick={()=>act({type:'pick'})}><FolderPlus/>添加项目文件夹</button>
      </div>}
      {!studio && !!s.cwd && (!pinned||active) && <>
      {active && <Conversation inspect={inspect} jump={jump?.id===active.id?jump:undefined} act={act} busy={working||full} handoff={text=>{quote(text);setPanel('handoff')}} key={active.id} chat={active} status={runs[active.id]?.status} retry={active.workflow?()=>act({type:'retry',id:active.id}):text=>send(text,true)}/>}
      <div className={(active?'dock':'welcome')+(uploads.files.length||uploads.reading?' with-files':'')}>
        {!active && <><Wave/><h1>{workflow?'和编排团队聊聊':'今天想做点什么？'}</h1></>}
        {!hasAgent && <div className="write-blocked" role="status">
          {currentTool?.chat||currentTool?.cli?'所选入口不可用，请改为自动或切换入口。':'请安装支持的桌面端或独立 CLI，再重新检测。'}
          {pinned?'请在主窗口设置。':<button onClick={()=>setPanel('settings')}>管理接入方式</button>}
        </div>}
        {writeBlocked && <div className="write-blocked" role="alert">
          Windows 限制了当前 Tide，Codex 无法写入。请从常规安装目录启动，或
          <button disabled={projectBusy} onClick={()=>act({type:'access',id:s.active,path:s.cwd,access:'read-only'})}>切回只读</button>
        </div>}
        {active&&<Queue chat={active} act={act} waiting={paused}/>}
        <div className="composer">
          {working&&<div className="enqueue-line"><span>执行中 · Enter 将下一条要求加入队列</span><button disabled={submitting||!!uploads.reading||(!draft.trim()&&!uploads.files.length)} onClick={()=>send(draft)}><ListPlus/>加入队列</button></div>}
          <input hidden type="file" multiple ref={uploads.picker} onChange={e=>{const files=Array.from(e.target.files??[]);e.target.value='';void uploads.add(files);input.current?.focus()}}/>
          <FileList key={fileKey} files={uploads.files} remove={uploads.remove} locked={!!uploads.reading||submitting}/>
          {uploads.reading?<div className="file-notice">正在处理 {uploads.reading}…</div>:!!uploads.files.length&&<div className="file-notice">{uploads.files.length}/8 · {workflow?'入口节点默认接收附件；下游按节点设置':'将发送图片和文件正文'} · 点击附件预览</div>}
          <textarea ref={input} readOnly={submitting} onPaste={e=>{if(e.clipboardData.files.length){e.preventDefault();if(!submitting)void uploads.add(Array.from(e.clipboardData.files))}}} rows={1} maxLength={50000} value={draft} placeholder={working?'输入下一条要求…':paused?'请先在上方确认节点结果或结束本轮…':hasAgent ? `向 ${workflow?.name??names[s.agent]} 发送消息…` : '请先安装或选择可用的智能体'}
            onChange={e=>change(e.target.value)} onKeyDown={e=>{
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if(hasAgent) send(draft) }
            }}/>
          <div className="tools">
            <div className="attach-tools"><button className="attach" disabled={!!uploads.reading||submitting} title="添加文件或图片 · 支持拖入、粘贴截图" aria-label="添加文件或图片" onClick={()=>uploads.picker.current?.click()}><Paperclip/></button>
              <button className="attach" title="仅引用项目路径（不发送文件内容）" aria-label="引用项目文件路径" onClick={()=>reference()}><AtSign/></button></div>
            <button disabled={!!pinned} className="chooser" title="选择智能体或已保存的编排" onClick={e=>{e.stopPropagation(); setMenu(undefined);setPanel(panel==='picker'?null:'picker')}}>
              {workflow?<><Workflow/><span title={workflow.name}>{workflow.name}</span></>:<><AgentIcon agent={s.agent} size={18}/>{names[s.agent]}</>}<ChevronDown/>
            </button>
            {panel==='picker' && targets}
            {!pinned&&workflow && <button className="flow-info" onClick={()=>openStudio(workflow.id)} title="查看对应编排模板，修改仅影响新对话"><Workflow/>{'stages' in workflow?workflow.stages.length:workflow.steps.length} 个节点</button>}
            {!pinned&&workflow&&<select className="context-switch" aria-label="此对话的上下文策略"
              disabled={working||paused||submitting} value={context}
              title="仅改变本对话后续执行。无损去重会将完整问题发给各角色，所选上下文不截断；其他策略有长度限制。"
              onChange={async e=>{const mode=e.target.value as ContextMode
                if(!active)setDraftContext({key:draftKey,mode})
                else if(!await act({type:'context',id:active.id,mode}))return
                toast('本对话后续执行：'+contextNames[mode]+(mode==='smart'?' · 每个角色接收完整问题':''))}}>
              {Object.entries(contextNames).map(([key,label])=><option key={key} value={key}>{label}</option>)}
            </select>}
            {!workflow&&currentTool&&selectable(s.agent)&&<RuntimePicker {...runtimeProps(currentTool)} pinned={!!pinned} open={panel==='mode'}
              toggle={()=>{setMenu(undefined);setPanel(panel==='mode'?null:'mode')}} scan={scan}/>}
            {!pinned&&hasAgent && !workflow && <ModelPicker agent={s.agent} catalog={s.catalogs[s.agent]??null} choice={choice} locked={working} panel={panel}
              toggle={next=>{setMenu(undefined);setPanel(panel===next?null:next)}} select={select} refresh={()=>act({type:'scan'})}/>}
            <b/><AccessPicker key={s.cwd} cwd={s.cwd} access={access} restricted={s.restricted} restrictedCodex={restrictedCodex} locked={projectBusy}
              open={panel==='access'} toggle={()=>{setMenu(undefined);setPanel(panel==='access'?null:'access')}}
              choose={async mode=>{clear();if(mode!==access && await act({type:'access',id:s.active,path:s.cwd,access:mode}))toast(mode==='workspace-write'?'文件夹写入检查通过，已启用工作区读写':'已切换为只读')}}/>
            <span className="hint">Shift + Enter 换行</span>
            <button aria-label={working?'停止生成':'发送'} title={working?'停止生成':'发送 (Enter)'} disabled={!working && (writeBlocked || !hasAgent || paused || full || submitting || !!uploads.reading || (!draft.trim()&&!uploads.files.length))}
              className="send" onClick={()=>working && active ? act({type:'stop',id:active.id}) : send(draft)}>{working ? <Square fill="currentColor"/> : <ArrowUp/>}</button>
          </div>
        </div>
        {!active && <div className="prompts">{prompts.map(({label,text,icon:Icon})=><button key={label} onClick={()=>{ change(text);input.current?.focus() }}><Icon/>{label}</button>)}</div>}
      </div>
      </>}
    </main>
    {panel==='activity'&&<Modal close={clear} title={'项目动态 · '+basename(s.cwd)}><Activity key={s.cwd} s={s} initial={snapshot}/></Modal>}
    {panel==='runs' && <Modal close={clear} title={'运行中的对话 · '+tasks.length+'/4'}>
      <div className="task-list">{tasks.map(c=><div key={c.id}>
        <button onClick={()=>open(c.id)}><span>{c.title}<small>{runs[c.id].status}</small></span></button>
        <button title="在独立窗口打开" onClick={()=>act({type:'popout',id:c.id})}><PanelsTopLeft/></button>
        <button title="仅停止此对话" onClick={()=>act({type:'stop',id:c.id})}><Square/>停止</button>
      </div>)}{!tasks.length&&<p>所有任务已结束。</p>}</div>
    </Modal>}
    {panel==='handoff' && <Modal close={clear} title="交给其他智能体或编排">
      <p>只带入这轮问题与公开答复，不附带原文件。选择后会打开新对话草稿，确认发送前不会调用模型。</p>
      <textarea className="handoff-draft" value={transfer} onChange={e=>quote(e.target.value)} rows={5}/>
      {Object.keys(drafts).some(k=>k.startsWith('[')&&drafts[k]) && <p>继续会替换尚未发送的新对话草稿，请先确认。</p>}
      {transfer.length>50000 && <p>内容超过 50000 字符，请先精简。</p>}
      <div className="results handoff-list">{s.tools.filter(t=>t.path&&selectable(t.id)).map(t=><button disabled={!transfer.trim()||transfer.length>50000} key={t.id} onClick={()=>forward(t.id)}><AgentIcon agent={t.id}/>{names[t.id]}</button>)}
      {availableFlows.map(f=><button disabled={!transfer.trim()||transfer.length>50000} key={f.id} onClick={()=>forward(s.agent,f.id)}><Workflow/><span>{f.name}</span><small>{f.steps.length} 节点</small></button>)}</div>
    </Modal>}
    {panel==='custom' && <Modal close={clear} title="输入模型 ID">
      <form onSubmit={e=>{e.preventDefault(); void select({model:String(new FormData(e.currentTarget).get('model')).trim(),effort:null})}}>
        <p>输入 {names[s.agent]} 已配置的模型 ID。未列出的模型由智能体验证，思考程度跟随默认设置。</p>
        <input name="model" required autoFocus maxLength={200} defaultValue={choice.model ?? ''} placeholder="模型 ID"/>
        <footer><button type="button" onClick={clear}>取消</button><button className="new">使用模型</button></footer>
      </form>
    </Modal>}
    {panel==='files'&&s.cwd&&<Modal close={clear} title="项目文件">
      <ProjectFiles key={s.cwd} project={s.cwd} insert={path=>{clear();void reference([path])}}/>
    </Modal>}
    {panel==='search' && <Modal close={clear} title="搜索对话">
      <ChatSearch chats={s.chats} project={s.cwd} open={open}/>
    </Modal>}
    {panel==='settings' && <Modal close={clear} title="设置">
      <h3>本机智能体<button title="重新检测" onClick={scan}><RefreshCw/></button></h3>
      <p>自动优先使用独立 CLI，没有时使用桌面端。聊天使用桌面端内置运行时。两种方式均在 Tide 内流式显示，适用于该智能体的所有对话和编排。</p>
      {s.tools.filter(t=>selectable(t.id)).map(t=><RuntimeSettings key={t.id} {...runtimeProps(t)}/>)}
      <label className="notice-check"><input type="checkbox" checked={!s.quiet} onChange={e=>act({type:'quiet',quiet:!e.target.checked})}/>后台任务完成、失败或等待人工确认时桌面提醒</label>
      <button className="review-link" onClick={()=>act({type:'testnotice'})}>测试桌面提醒</button>
      <h3>当前工作目录</h3><p>{s.cwd||'尚未添加项目'}</p>
      <h3>本机对话记录{s.restricted?' · 备用目录':''}</h3><p>{s.file}</p>
      {s.restricted && <p>Windows 限制了当前进程的写入权限。Tide 记录与原目录独立保存。Codex 和 DSH 使用独立会话目录，旧会话若无法续聊，请新建对话。</p>}
      <h3>关于 Tide · v0.9.1</h3><p>对话历史按本机项目文件夹分类保存，模型请求由所选智能体的本机运行时按其已有配置处理。切换项目会新建对话；在普通对话中切换智能体会保留原消息，并在下一次发送时把此前的对话文本交给新智能体继续。原对话可从项目分组恢复。</p>
    </Modal>}
    {removing&&<RemoveProjectDialog project={removing} state={s} close={clear} confirm={async(purge,expected)=>{
      const ok=await act({type:'remove_project',path:removing.path,purge,expected})
      clear()
      if(ok)toast(purge?'已移除项目并删除对应的 Tide 对话':'已移除项目，原文件夹未改动')
    }}/>}
    {target && (panel==='rename' || panel==='delete') && <Modal close={clear} title={panel==='rename'?'重命名对话':'删除对话？'}>
      <form onSubmit={e=>{e.preventDefault(); void act(panel==='rename'? {type:'rename',id:target.id,title:String(new FormData(e.currentTarget).get('title'))} : {type:'delete',id:target.id}); clear()}}>
        {panel==='rename'? <input autoFocus name="title" required defaultValue={target.title} maxLength={80}/> : <p>从 Tide 删除「{target.title}」及其消息、队列、快照和附件副本。不会删除智能体自身保存的记录。</p>}
        <footer><button type="button" onClick={clear}>取消</button><button className={panel==='rename'?'new':'danger'}>{panel==='rename'?'保存':'删除'}</button></footer>
      </form>
    </Modal>}
    {notice && <div className="toast">{notice}</div>}
  </div>
}
createRoot(document.getElementById('root')!).render(window.tideViewer?<Suspense fallback={null}><Viewer info={window.tideViewer}/></Suspense>:window.tideNotice?<Notice/>:<App/>)
