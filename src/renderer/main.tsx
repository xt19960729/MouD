import './bridge'
import { memo, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createRoot } from 'react-dom/client'
import Markdown, {type Components} from 'react-markdown'
import remarkGfm from 'remark-gfm'
import {
  Workflow, ArrowUp, ArrowDown, Forward, AtSign, Paperclip, Bug, Check, ChevronDown, CodeXml, Copy, Ellipsis, FlaskConical,
  Folder, FolderOpen, MessageSquare, MessagesSquare, Minus, PanelLeft, PencilLine,
  RefreshCw, RotateCcw, Search, Settings2, ShieldCheck, Square, SquarePen, Trash2, X
} from 'lucide-react'
import { names, type Agent, type State, type Chat, type Message, type Snapshot, type Action, type Selection } from '../shared/model'
import logo from '../../resources/mark.svg'
import { AgentIcon, Wave } from './Art'
import { Studio } from './Studio'
import { label, ModelPicker, type ChoicePanel } from './ModelPicker'
import { Timeline } from './Timeline'
import { FileList, useFiles } from './Attachments'
import './style.css'


const prompts = [
  { icon: FolderOpen, label:'了解项目', text:'请阅读当前项目，介绍它的用途、技术栈、目录结构和启动方式。' },
  { icon: CodeXml, label:'审查代码', text:'请审查当前项目的代码，优先列出可能的逻辑错误，并标注涉及的文件和改进建议。' },
  { icon: Bug, label:'分析报错', text:'请帮我定位下面这个报错的原因，并给出解决步骤：\n' },
  { icon: FlaskConical, label:'设计测试', text:'请分析当前项目的核心流程，设计一组包含正常路径和边界情况的测试用例。' }
]
function basename(path: string) { return path.split(/[\\/]/).pop() || path }
function when(ts: number) {
  const today = new Date().setHours(0,0,0,0)
  if (ts >= today) return new Date(ts).toTimeString().slice(0,5)
  if (ts >= today - 86400000) return '昨天'
  return new Date(ts).toLocaleDateString('zh-CN', {month:'numeric', day:'numeric'})
}
function Modal({title, close, children}: {title: string; close: () => void; children: ReactNode}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(() => { ref.current?.showModal() }, [])
  return <dialog ref={ref} onCancel={close} onClick={e => { if (e.target === e.currentTarget) close() }}>
    <section><header><h2>{title}</h2><button aria-label="关闭弹窗" onClick={close}><X/></button></header>{children}</section>
  </dialog>
}
function CopyButton({ text, label='复制回复' }: { text: string; label?:string }) {
  const [copied, set] = useState(false)
  return <button className="copy" title={copied?'已复制':label} aria-label={copied?'已复制':label} onClick={async () => {
    await navigator.clipboard.writeText(text); set(true); setTimeout(() => set(false), 1400)
  }}>{copied ? <Check/> : <Copy/>}</button>
}
const markdownParts:Components = {
  img: ({alt}) => <span>{alt}</span>,
  a: ({children,href}) => <span title={href}>{children} {href}</span>,
  pre: ({node,children}) => {
    const code=node?.children[0]
    if(code?.type!=='element'||code.tagName!=='code')return <pre>{children}</pre>
    const raw=code.children.map(c=>c.type==='text'?c.value:'').join('')
    const lang=String(code.properties.className??'').match(/language-([^,\s]+)/)?.[1]
    return <div className="snippet"><div>{lang||'代码'}<CopyButton text={raw.replace(/\n$/,'')} label="复制代码"/></div><pre>{children}</pre></div>
  }
}
const Answer = memo(function Answer({text}:{text:string}) {
  return <Markdown remarkPlugins={[remarkGfm]} components={markdownParts}>{text}</Markdown>
})
function Trace({flow,reply}:{flow:Snapshot;reply:Message}) {
  const [expanded,expand]=useState<boolean>()
  const done=reply.nodes.filter(n=>n.status==='done').length
  const running=reply.nodes.filter(n=>n.status==='running').length
  const visible=expanded??!!(reply.pending||reply.error)
  return <div className="trace">
    <button className="trace-head" aria-expanded={visible} onClick={()=>expand(!visible)}>
      <Workflow/><strong>{flow.name}</strong><small>{done} / {reply.nodes.length} 完成{running>1?` · ${running} 个并行`:''}</small><ChevronDown/>
    </button>
    {visible && <div className="trace-list">{reply.nodes.map((n,i)=>{
      const st=flow.stages[i],role=st.role
      const upstream=st.inputs.map(id=>flow.stages.findIndex(p=>p.id===id)+1)
      const final=!flow.stages.some(p=>p.inputs.includes(st.id))
      return <details key={st.id} className={'trace-node '+n.status}>
        <summary><ChevronDown/><AgentIcon agent={role.agent} size={16}/><strong>{i+1} · {role.name}</strong>
          <small>{final?'最终答复':upstream.length?'接收 '+upstream.join('、'):'接收问题'}</small>
          <span>{{waiting:reply.pending?'等待中':'未执行',running:'执行中',done:'已完成',failed:'失败',stopped:'已停止'}[n.status]}</span>
        </summary>
        <div className="trace-content"><small>{names[role.agent]} · {role.selection.model??'默认模型'} · {label(role.selection.effort??'自动')}</small>
          {st.note && <p>{st.note}</p>}{n.error && <div className="error">{n.error}</div>}
          {n.text && <><div>{n.text}</div><CopyButton text={n.text}/></>}
        </div>
      </details>
    })}</div>}
  </div>
}

function Conversation({chat, status, retry,handoff}: {handoff:(text:string)=>void; chat: Chat; status?: string; retry: (text: string) => void}) {
  const stages=chat.workflow?.stages
  const area = useRef<HTMLDivElement>(null)
  const stay = useRef(true)
  const [away,setAway]=useState(false)
  useLayoutEffect(() => {
    if (stay.current && area.current) area.current.scrollTop = area.current.scrollHeight
  }, [chat])
  return <div className="thread-pane"><div className="scroll" ref={area} onScroll={({currentTarget:t}) => { stay.current = t.scrollTop + t.clientHeight > t.scrollHeight - 90; setAway(!stay.current) }}>
    <div className="messages">
      {chat.messages.map((m, i) => m.role === 'user' ? <div key={i} className="mine"><FileList files={m.files}/>{m.text}</div> :
        <article key={i}>
          {chat.workflow ? <><Trace flow={chat.workflow} reply={m}/>{m.text && <div className="author"><Check/>最终答复</div>}</> : <div className="author"><AgentIcon agent={chat.agent} size={21}/>{names[chat.agent]}</div>}
          {!chat.workflow && <Timeline m={m} status={status}/>}
          {m.text && <div className={'markdown'+(m.pending?' streaming':'')}><Answer text={m.text}/></div>}
          {m.pending && !!chat.workflow && <div className="thinking"><i/>{status}</div>}
          {m.error && <div className="error">{m.error}{i === chat.messages.length-1 && <button onClick={() => retry(chat.messages[i-1].text)}><RotateCcw/>{stages?'重试未完成的节点':'重试'}</button>}</div>}
          {!m.pending && m.text && <div className="answer-buttons"><CopyButton text={m.text}/>
            {!m.error&&<button title="把本轮问题及回答带入新对话" onClick={()=>handoff('请根据以下交接内容继续处理：\n\n原问题：'+chat.messages[i-1].text+'\n\n已有答复：\n'+m.text+'\n\n我的补充要求：')}><Forward/>交接</button>}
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
  const [panel, setPanel] = useState<'handoff'|'search'|'settings'|'picker'|'rename'|'delete'|ChoicePanel|null>(null)
  const [menu, setMenu] = useState<string>()
  const [transfer,quote]=useState('')
  const [query, setQuery] = useState('')
  const [notice, setNotice] = useState('')
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const [compact, collapse] = useState(false)
  const [target, setTarget] = useState<Chat>()
  const input = useRef<HTMLTextAreaElement>(null)
  const timer = useRef<number>(0)
  const [dropping,drop]=useState(false)
  const [submitting,submit]=useState(false)
  const draftKey = s?.active ?? 'new'
  const fileKey=s?.active??JSON.stringify([s?.cwd,s?.agent,s?.flow??null])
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
  function clear() { setPanel(null); setMenu(undefined); setQuery('') }
  function openStudio(id?:string){ design({id}); clear(); showStudio(true); visit(true); void act({type:'studio'}) }
  function start(agent: Agent,flow?:string) { clear(); showStudio(false); void act({type:'new', agent,flow}); requestAnimationFrame(() => input.current?.focus()) }
  function open(id: string) { clear(); showStudio(false); void act({type:'open', id}) }
  async function send(text:string,retry=false) {
    if (!s || s.running || submitting || uploads.reading || (!text.trim()&&!uploads.files.length))return
    const files=retry?[]:uploads.files.map(({name,mime,data})=>({name,mime,data}))
    submit(true)
    try{
      if(await act({type:'send',text,files,retry,id:s.active,agent:s.agent,flow:workflow?.id})&&!retry){change('');uploads.clear()}
    }finally{submit(false)}
  }
  useEffect(() => {
    const unsub = window.tide.subscribe(setState); return unsub
  }, [])
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {clear();drop(false)}
      if (!e.ctrlKey || document.querySelector('dialog')) return
      if (e.key === 'n' && s) { e.preventDefault(); start(s.agent) }
      if (e.key === 'k') { e.preventDefault(); clear(); setPanel('search') }
      if (e.key === 'b') collapse(v => !v)
    }
    window.addEventListener('keydown', key); return () => window.removeEventListener('keydown',key)
  }, [s])
  useLayoutEffect(() => {
    const t = input.current
    if (t) { t.style.height = '0'; t.style.height = Math.min(t.scrollHeight,155)+'px' }
  }, [draft, draftKey, s?.agent, studio])
  if (!s) return null
  const active = s.chats.find(c => c.id === s.active)
  const choice = active?.selection ?? s.preferences[s.agent] ?? {model:null, effort:null}
  const select = async (selection: Selection) => {
    if (await act({type:'select', id:s.active, agent:s.agent, selection})) {
      clear(); requestAnimationFrame(()=>input.current?.focus())
    }
  }
  const workflow=active?.workflow??s.library.flows.find(f=>f.id===s.flow)
  async function reference(){
    const field=input.current
    if(!field)return
    const from=field.selectionStart,to=field.selectionEnd
    try{
      const paths=await window.tide.references()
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
    setDrafts(prev=>({...prev,new:transfer}));quote('');clear();requestAnimationFrame(()=>{input.current?.focus();input.current?.setSelectionRange(transfer.length,transfer.length)})
  }
  const hasAgent = !!workflow || !!s.tools.find(t => t.id === s.agent)?.path
  const working = !!s.running && s.running === s.active
  const searchHits = panel!=='search'?[]:s.chats.filter(c => [c.title, c.cwd, names[c.agent], c.workflow?.name??'', ...c.messages.flatMap(m=>[m.text,...m.files.map(f=>f.name),...m.nodes.map(n=>n.text)])].some(t => t.toLowerCase().includes(query.toLowerCase())))
  const panelButton = <button title="切换侧栏 (Ctrl+B)" onClick={() => collapse(v=>!v)}><PanelLeft/></button>
  const pickFolder = <button className="folder" title={s.cwd + (active ? ' · 更改目录将开启新对话' : '')} onClick={()=>act({type:'pick'})}><Folder/><span>{basename(s.cwd)}</span><ChevronDown/></button>
  const agents = s.tools.map(tool => <button key={tool.id} className={'agent '+(!studio && !workflow && s.agent===tool.id?'selected':'')}
      title={tool.path || '未在本机找到此 CLI'} disabled={!tool.path} onClick={() => {
        if (tool.id === s.agent && !studio && !workflow) clear(); else start(tool.id)
      }}>
      <AgentIcon agent={tool.id}/>{names[tool.id]}
      {tool.path ? (panel === 'picker' && !workflow && s.agent === tool.id ? <Check className="chosen"/> : <i className="dot" title="已检测到"/>) : <small>未安装</small>}
    </button>)
  const scan = async () => { if (await act({type:'scan'})) toast('已重新检测本机智能体') }
  return <div className={'app '+(compact?'compact':'')} onClick={() => { if (panel==='picker' || panel==='model' || panel==='effort') setPanel(null); setMenu(undefined) }}>
    {!compact && <aside>
      <div className="brand" data-tauri-drag-region><img src={logo}/>Tide{panelButton}</div>
      <nav>
        <button className="new" onClick={()=>{if (!active) {change('');uploads.clear()} start(s.agent)}}><SquarePen/>新对话<kbd>Ctrl N</kbd></button>
        <button className="find" onClick={()=>setPanel('search')}><Search/>搜索对话<kbd>Ctrl K</kbd></button>
        <button className={'studio-link'+(studio?' selected':'')} onClick={()=>studio?showStudio(false):openStudio()}><Workflow/>智能体编排<small>{studio?'返回对话':'角色库'}</small></button>
      </nav>
      <div className="agent-list">
        <h3>本机智能体<button onClick={scan} title="重新检测"><RefreshCw/></button></h3>
        {agents}
      </div>
      {!!s.library.flows.length && <div className="flow-list">
        <h3>我的编排<button title="设计编排" onClick={()=>openStudio()}><PencilLine/></button></h3>
        <div>{s.library.flows.map(f=><button key={f.id} title={'用「'+f.name+'」新建对话'} className={'agent'+(!studio&&workflow?.id===f.id?' selected':'')} onClick={()=>start(s.agent,f.id)}>
          <Workflow/><span>{f.name}</span><small>{f.steps.length} 节点</small></button>)}</div>
      </div>}
      <h3 className="hist-title">历史对话</h3>
      <div className="history">
        {!s.chats.length && <div className="empty"><MessagesSquare/>暂无历史对话</div>}
        {s.chats.map((chat,i) => <div key={chat.id} className={'row '+(!studio && chat.id===s.active?'current':'')}>
          <button className="chat" title={chat.title+' · '+chat.cwd} onClick={()=>open(chat.id)}>
            {chat.id===s.running ? <i className="pulse"/> : chat.workflow?<Workflow/>:<MessageSquare/>}<span>{chat.title}</span><time>{when(chat.updated)}</time>
          </button>
          <button className="more" aria-label="对话选项" onClick={e=>{ e.stopPropagation(); setPanel(null); setMenu(menu===chat.id?undefined:chat.id) }}><Ellipsis/></button>
          {menu===chat.id && <div className={'options pop '+(i>1?'up':'')}>
            <button onClick={()=>{setTarget(chat);setPanel('rename')}}><PencilLine/>重命名</button>
            <button onClick={()=>{setTarget(chat);setPanel('delete')}} disabled={s.running===chat.id}><Trash2/>删除对话</button>
          </div>}
        </div>)}
      </div>
      <button className="settings" onClick={()=>setPanel('settings')}><Settings2/>设置<small>v0.6.0</small></button>
    </aside>}
    <main onDragOver={e=>{if(e.dataTransfer.types.includes('Files')){e.preventDefault();if(!studio&&!submitting){e.dataTransfer.dropEffect='copy';drop(true)}}}}
      onDragLeave={e=>{if(!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget)))drop(false)}}
      onDrop={e=>{e.preventDefault();drop(false);if(!studio&&!submitting)void uploads.add(Array.from(e.dataTransfer.files))}}>
      {dropping&&!studio&&<div className="drop-files"><Paperclip/>松开即可添加文件或图片</div>}
      <div className="titlebar" data-tauri-drag-region>
        {compact && <>{panelButton}<button title="新对话" onClick={()=>start(s.agent)}><SquarePen/></button></>}
        {studio || workflow ? <Workflow/> : <MessageSquare/>}<strong>{studio?'智能体编排':active?.title || workflow?.name || '新对话'}</strong>
        {pickFolder}<b/>
        <div className="window"><button aria-label="最小化" onClick={()=>act({type:'minimize'})}><Minus/></button>
          <button aria-label="最大化" onClick={()=>act({type:'maximize'})}>{s.maximized?<Copy/>:<Square/>}</button>
          <button aria-label="关闭" onClick={()=>act({type:'close'})}><X/></button>
        </div>
      </div>
      {s.warning && <div className="error">{s.warning}</div>}
      {s.running && (!working || studio) && <button className="background" onClick={()=>open(s.running!)}><i className="pulse"/>有任务正在运行，点击查看</button>}
      {visited && <div className="studio-pane" hidden={!studio}><Studio target={designTarget} s={s} act={act} toast={toast} onChat={id=>start(s.agent,id)}/></div>}
      {!studio && <>
      {active && <Conversation handoff={text=>{quote(text);setPanel('handoff')}} key={active.id} chat={active} status={s.status} retry={active.workflow?()=>act({type:'retry',id:active.id}):text=>send(text,true)}/>}
      <div className={(active?'dock':'welcome')+(uploads.files.length||uploads.reading?' with-files':'')}>
        {!active && <><Wave/><h1>{workflow?'和编排团队聊聊':'今天想做点什么？'}</h1></>}
        <div className="composer">
          <input hidden type="file" multiple ref={uploads.picker} onChange={e=>{const files=Array.from(e.target.files??[]);e.target.value='';void uploads.add(files);input.current?.focus()}}/>
          <FileList key={fileKey} files={uploads.files} remove={uploads.remove} locked={!!uploads.reading||submitting}/>
          {uploads.reading?<div className="file-notice">正在处理 {uploads.reading}…</div>:!!uploads.files.length&&<div className="file-notice">{uploads.files.length}/8 · {workflow?'附件内容将发送至本轮所有角色':'将发送图片和文件正文'} · 点击附件预览</div>}
          <textarea ref={input} readOnly={submitting} onPaste={e=>{if(e.clipboardData.files.length){e.preventDefault();if(!submitting)void uploads.add(Array.from(e.clipboardData.files))}}} rows={1} maxLength={50000} value={draft} placeholder={hasAgent ? `向 ${workflow?.name??names[s.agent]} 发送消息…` : '请先安装或选择可用的智能体'}
            onChange={e=>change(e.target.value)} onKeyDown={e=>{
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); if(hasAgent) send(draft) }
            }}/>
          <div className="tools">
            <div className="attach-tools"><button className="attach" disabled={!!uploads.reading||submitting} title="添加文件或图片 · 支持拖入、粘贴截图" aria-label="添加文件或图片" onClick={()=>uploads.picker.current?.click()}><Paperclip/></button>
              <button className="attach" title="仅引用项目路径（不发送文件内容）" aria-label="引用项目文件路径" onClick={reference}><AtSign/></button></div>
            <button className="chooser" title="选择智能体或已保存的编排" onClick={e=>{e.stopPropagation(); setMenu(undefined);setPanel(panel==='picker'?null:'picker')}}>
              {workflow?<><Workflow/><span title={workflow.name}>{workflow.name}</span></>:<><AgentIcon agent={s.agent} size={18}/>{names[s.agent]}</>}<ChevronDown/>
            </button>
            {panel==='picker' && <div className="pop picker targets">
              <h3>{active?'切换对话对象将新建对话':'选择智能体'}</h3>{agents}
              <h3>已保存的编排<button title="设计编排" onClick={()=>openStudio()}><PencilLine/></button></h3>
              {s.library.flows.map(f=><button key={f.id} title={f.name} className="agent" onClick={()=>workflow?.id===f.id?clear():start(s.agent,f.id)}><Workflow/><span>{f.name}</span><small>{f.steps.length} 节点</small>{workflow?.id===f.id&&<Check className="chosen"/>}</button>)}
              {!s.library.flows.length && <button className="agent" onClick={()=>openStudio()}><Workflow/>创建编排</button>}
            </div>}
            {workflow && <button className="flow-info" onClick={()=>openStudio(workflow.id)} title="查看对应编排模板，修改仅影响新对话"><Workflow/>{'stages' in workflow?workflow.stages.length:workflow.steps.length} 个节点</button>}
            {hasAgent && !workflow && <ModelPicker agent={s.agent} catalog={s.catalogs[s.agent]??null} choice={choice} locked={working} panel={panel}
              toggle={next=>{setMenu(undefined);setPanel(panel===next?null:next)}} select={select} refresh={()=>act({type:'scan'})}/>}
            <b/><span className="read" title="仅请求分析与对话，不授予项目写入权限"><ShieldCheck/>{workflow?'只读 / 计划':s.agent==='codex'?'只读模式':'计划模式'}</span>
            <span className="hint">Shift + Enter 换行</span>
            <button aria-label={working?'停止生成':'发送'} title={working?'停止生成':'发送 (Enter)'} disabled={!working && (!hasAgent || !!s.running || submitting || !!uploads.reading || (!draft.trim()&&!uploads.files.length))}
              className="send" onClick={()=>working ? act({type:'stop'}) : send(draft)}>{working ? <Square fill="currentColor"/> : <ArrowUp/>}</button>
          </div>
        </div>
        {!active && <div className="prompts">{prompts.map(({label,text,icon:Icon})=><button key={label} onClick={()=>{ change(text);input.current?.focus() }}><Icon/>{label}</button>)}</div>}
      </div>
      </>}
    </main>
    {panel==='handoff' && <Modal close={clear} title="交给其他智能体或编排">
      <p>只带入这轮问题与公开答复，不附带原文件。选择后会打开新对话草稿，确认发送前不会调用模型。</p>
      <textarea className="handoff-draft" value={transfer} onChange={e=>quote(e.target.value)} rows={5}/>
      {drafts.new && <p>继续会替换尚未发送的新对话草稿，请先确认。</p>}
      {transfer.length>50000 && <p>内容超过 50000 字符，请先精简。</p>}
      <div className="results handoff-list">{s.tools.filter(t=>t.path).map(t=><button disabled={!transfer.trim()||transfer.length>50000} key={t.id} onClick={()=>forward(t.id)}><AgentIcon agent={t.id}/>{names[t.id]}</button>)}
      {s.library.flows.map(f=><button disabled={!transfer.trim()||transfer.length>50000} key={f.id} onClick={()=>forward(s.agent,f.id)}><Workflow/><span>{f.name}</span><small>{f.steps.length} 节点</small></button>)}</div>
    </Modal>}
    {panel==='custom' && <Modal close={clear} title="输入模型 ID">
      <form onSubmit={e=>{e.preventDefault(); void select({model:String(new FormData(e.currentTarget).get('model')).trim(),effort:null})}}>
        <p>输入 {names[s.agent]} 已配置的模型 ID。未列出的模型由智能体验证，思考程度跟随默认设置。</p>
        <input name="model" required autoFocus maxLength={200} defaultValue={choice.model ?? ''} placeholder="模型 ID"/>
        <footer><button type="button" onClick={clear}>取消</button><button className="new">使用模型</button></footer>
      </form>
    </Modal>}
    {panel==='search' && <Modal close={clear} title="搜索对话">
      <input autoFocus placeholder="搜索标题、内容或目录" value={query} onChange={e=>setQuery(e.target.value)}/>
      <div className="results">{searchHits.length ? searchHits.map(chat=><button key={chat.id} onClick={()=>open(chat.id)}>{chat.workflow?<Workflow/>:<AgentIcon agent={chat.agent}/>}<span>{chat.title}</span><small>{when(chat.updated)}</small></button>):<p>没有找到对话</p>}</div>
    </Modal>}
    {panel==='settings' && <Modal close={clear} title="设置">
      <h3>本机智能体<button title="重新检测" onClick={scan}><RefreshCw/></button></h3>
      {s.tools.map(t=><div key={t.id} className="info"><AgentIcon agent={t.id}/><div>{names[t.id]}<small>{t.path||`未检测到 ${t.id} 命令，请安装 CLI 并登录后重新检测。`}</small></div></div>)}
      <h3>当前工作目录</h3><p>{s.cwd}</p>
      <h3>关于 Tide · v0.6.0</h3><p>对话历史保存在本机，模型请求由所选 CLI 按其已有配置处理。切换智能体或目录会新建对话，原对话可从历史记录恢复。</p>
    </Modal>}
    {target && (panel==='rename' || panel==='delete') && <Modal close={clear} title={panel==='rename'?'重命名对话':'删除对话？'}>
      <form onSubmit={e=>{e.preventDefault(); void act(panel==='rename'? {type:'rename',id:target.id,title:String(new FormData(e.currentTarget).get('title'))} : {type:'delete',id:target.id}); clear()}}>
        {panel==='rename'? <input autoFocus name="title" required defaultValue={target.title} maxLength={80}/> : <p>从 Tide 删除「{target.title}」及其消息和附件副本。不会删除智能体自身保存的记录。</p>}
        <footer><button type="button" onClick={clear}>取消</button><button className={panel==='rename'?'new':'danger'}>{panel==='rename'?'保存':'删除'}</button></footer>
      </form>
    </Modal>}
    {notice && <div className="toast">{notice}</div>}
  </div>
}
createRoot(document.getElementById('root')!).render(<App/>)

