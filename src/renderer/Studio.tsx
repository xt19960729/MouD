import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Check, ChevronDown, MessageSquare, PencilLine, Plus, RefreshCw, Save, Search, Trash2, Users, Workflow, X } from 'lucide-react'
import { Graph, layout, createStep } from './Graph'
import { names, type Agent, type Flow, type Role, type Selection, type State, type Step, type Action } from '../shared/model'
import { AgentIcon } from './Art'
import { label } from './ModelPicker'
import './studio.css'

type Act = (action:Action)=>Promise<boolean>
const empty: Selection = {model:null,effort:null}
const blankFlow = ():Flow => ({id:crypto.randomUUID(),name:'',steps:[]})
const colors = ['mint','lilac','amber','blue']
function Badge({role}:{role:Role}) {
  const color = colors[Array.from(role.id).reduce((a,c)=>a+c.charCodeAt(0),0)%colors.length]
  return <span className={'role-badge '+color}><AgentIcon agent={role.agent} size={19}/></span>
}
function Dialog({close,title,children}:{close:()=>void;title:string;children:ReactNode}) {
  const ref = useRef<HTMLDialogElement>(null)
  useEffect(()=>{ref.current?.showModal()},[])
  return <dialog className="studio-dialog" ref={ref} onCancel={close}><section>
    <header><h2>{title}</h2><button aria-label="关闭" onClick={close}><X/></button></header>{children}
  </section></dialog>
}
function RoleEditor({s,initial,close,used}:{s:State;initial:Role;close:()=>void;used:boolean}) {
  const [role,set] = useState(initial)
  const [error,fail] = useState('')
  const [custom,setCustom] = useState(false)
  const [confirm,ask] = useState(false)
  const existing = s.library.roles.some(r=>r.id===role.id)
  const catalog = s.catalogs[role.agent]
  const {model,effort}=role.selection
  const info = catalog?.models.find(m=>m.id===(model??catalog.current))
  const levels = info?.efforts??[]
  const manual = custom || !!(model && catalog && !info)
  const configured = !model && catalog?.configured_effort
  const auto = configured && levels.includes(configured) ? configured : info?.default_effort
  const choose = (selection:Selection) => {set({...role,selection});fail('')}
  const submit = async (action:Action) => {
    try { await window.tide.act(action); close() } catch(e) {fail(String(e));ask(false)}
  }
  return <Dialog title={existing?'编辑角色':'新建角色'} close={close}>
    <form onSubmit={e=>{e.preventDefault();void submit({type:'role',role})}}>
      <label>角色名称<input required autoFocus maxLength={32} placeholder="例如：产品经理" value={role.name} onChange={e=>set({...role,name:e.target.value})}/></label>
      <label>本机智能体<select value={role.agent} onChange={e=>{setCustom(false);fail('');set({...role,agent:e.target.value as Agent,selection:empty})}}>
        {s.tools.map(t=><option disabled={!t.path} value={t.id} key={t.id}>{names[t.id]}{!t.path?' · 未安装':''}</option>)}
      </select></label>
      <div className="role-pair"><label>模型<select disabled={!catalog} value={manual?'$custom':model??''} onChange={e=>{const v=e.target.value;setCustom(v==='$custom');choose({model:v==='$custom'?'':v||null,effort:null})}}>
        <option value="">{catalog?`跟随智能体${catalog.current?' · '+catalog.current:''}`:'等待读取模型'}</option>
        {catalog?.models.map(m=><option value={m.id} key={m.id}>{m.id}</option>)}<option value="$custom">输入模型 ID…</option>
      </select></label>
      <label>思考程度<select value={effort??''} disabled={!levels.length && !effort} onChange={e=>choose({model,effort:e.target.value||null})}>
        <option value="">自动{auto?' · '+label(auto):''}</option>
        {effort && !levels.includes(effort) && <option disabled value={effort}>请重选档位</option>}
        {levels.map(v=><option key={v} value={v}>{label(v)} · {v}</option>)}
      </select></label></div>
      {manual && <input aria-label="模型 ID" required maxLength={200} placeholder="填写模型 ID" value={model??''} onChange={e=>choose({model:e.target.value,effort:null})}/>}
      {catalog?.notice && <p>{catalog.notice}</p>}
      <label>角色职责<textarea required maxLength={8000} rows={5} value={role.duty} placeholder="描述角色要做什么、遵循什么规则、输出什么内容…" onChange={e=>set({...role,duty:e.target.value})}/></label>
      {used && <p>保存后将更新引用此角色的流程，不影响已经开始的任务。</p>}
      {error && <div className="error">{error}</div>}
      <footer>{existing && <button className="remove" type="button" onClick={()=>confirm?submit({type:'remove',kind:'role',id:role.id}):ask(true)}><Trash2/>{confirm?'确认删除':'删除角色'}</button>}
        <button type="button" onClick={close}>取消</button><button className="new" disabled={!catalog}>保存角色</button></footer>
    </form>
  </Dialog>
}

function describe(role:Role,s:State){
  const c=s.catalogs[role.agent], model=role.selection.model??c?.current
  const info=c?.models.find(m=>m.id===model)
  const effort=role.selection.effort??(!role.selection.model && c?.configured_effort && info?.efforts.includes(c.configured_effort)?c.configured_effort:info?.default_effort)
  return `${names[role.agent]} · ${model??'默认模型'} · ${effort?label(effort):'自动'}`
}
export function Studio({s,act,onChat,toast,target}:{target:{id?:string};s:State;act:Act;onChat:(id:string)=>void;toast:(text:string)=>void}) {
  const {roles,flows}=s.library
  const [drafts,setDrafts]=useState<Flow[]>(()=>flows.length?flows:[blankFlow()])
  const [id,pick]=useState(()=>{
    const current=s.chats.find(c=>c.id===s.active)?.workflow?.id??s.flow
    return drafts.find(d=>d.id===current)?.id??drafts[0].id
  })
  const [editing,edit]=useState<Role>()
  const [query,filter]=useState('')
  const [confirm,ask]=useState(false)
  const [busy,wait]=useState(false)
  const [node,setNode]=useState<Step>()
  const flow=drafts.find(d=>d.id===id)!
  const saved=flows.find(f=>f.id===id)
  const dirty=!saved||flow.name!==saved.name||flow.steps.length!==saved.steps.length||flow.steps.some((n,i)=>{
    const t=saved.steps[i];return n.id!==t.id||n.x!==t.x||n.y!==t.y||n.role!==t.role||n.note!==t.note||JSON.stringify(n.inputs)!==JSON.stringify(t.inputs)
  })
  const byId=(value:string)=>roles.find(r=>r.id===value)
  const patch=(changes:Partial<Flow>)=>setDrafts(drafts.map(d=>d.id===id?{...d,...changes}:d))
  const switchTo=(value:string)=>{pick(value);setNode(undefined)}
  useEffect(()=>{
    if(target.id && drafts.some(f=>f.id===target.id))switchTo(target.id)
    else if(target.id)toast('此模板已删除，对话仍使用原来的编排')
  },[target])
  function create(){
    const f=blankFlow();setDrafts([...drafts,f]);switchTo(f.id)
  }
  function add(role:string){
    if(flow.steps.length>=24){toast('每个编排最多 24 个节点');return}
    const step=createStep(flow.steps,role);patch({steps:[...flow.steps,step]})
    requestAnimationFrame(()=>document.getElementById('node-'+step.id)?.scrollIntoView({block:'nearest',inline:'nearest'}))
  }
  function example(){
    const steps=roles.slice(0,3).map(r=>createStep([],r.id))
    steps[2].inputs=[steps[0].id,steps[1].id]
    patch({steps:layout(steps),name:flow.name||'并行分析与汇总'})
  }
  async function remove(){
    ask(false)
    if(saved && !await act({type:'remove',kind:'flow',id})) return
    const rest=drafts.filter(d=>d.id!==id); if(!rest.length)rest.push(blankFlow());setDrafts(rest);switchTo(rest[0].id)
  }
  async function save(chat=false){
    if(busy)return
    wait(true)
    try {
      if(dirty && !await act({type:'flow',flow})) return
      patch({name:flow.name.trim()})
      if(chat)onChat(id);else toast('编排已保存，可在聊天输入框中选择')
    }finally{wait(false)}
  }
  const makeRole=()=>edit({id:crypto.randomUUID(),agent:s.tools.find(t=>t.id===s.agent && t.path)?.id??s.tools.find(t=>t.path)?.id??s.agent,name:'',duty:'',selection:empty})
  const visible=roles.filter(r=>[r.name,r.duty,names[r.agent]].join(' ').toLowerCase().includes(query.trim().toLowerCase()))
  return <div className="studio">
    <div className="studio-bar">
      <Workflow/><div className="flow-select"><select aria-label="切换流程" value={id} onChange={e=>switchTo(e.target.value)}>{drafts.map((d,i)=><option key={d.id} value={d.id}>{d.name||`未命名流程 ${i+1}`}</option>)}</select><ChevronDown/></div>
      <button onClick={create}><Plus/>新建流程</button><div className="spacer"/>
      <button title="删除当前流程" onClick={()=>ask(true)}><Trash2/></button>
      <button className="outline" disabled={!dirty||busy} onClick={()=>save()}>{dirty?<Save/>:<Check/>}{dirty?'保存':'已保存'}</button>
      <button className="new" disabled={busy||!flow.steps.length||!flow.name.trim()} onClick={()=>save(true)}><MessageSquare/>{dirty?'保存并对话':'开始对话'}</button>
    </div>
    <div className="studio-grid">
      <Graph key={id} flow={flow} roles={roles} change={steps=>patch({steps})} rename={name=>patch({name})} note={setNode} describe={r=>describe(r,s)} toast={toast} example={example}/>
      <section className="library">
        <div className="lib-head"><Users/>角色库<small>{roles.length}</small><div className="spacer"/><button title="刷新本机模型" onClick={()=>act({type:'scan'})}><RefreshCw/></button></div>
        <button className="create-role" onClick={makeRole}><Plus/>新建角色</button>
        <div className="role-search"><Search/><input placeholder="搜索角色或职责" id="role-search" value={query} onChange={e=>filter(e.target.value)}/></div>
        <div className="role-list">{visible.map(r=><div key={r.id} className="role-card" draggable onDragStart={e=>{e.dataTransfer.setData('tide/role',r.id);e.dataTransfer.effectAllowed='copy'}}>
          <div><Badge role={r}/><button className="role-title" onClick={()=>edit(r)} title="编辑角色">{r.name}</button><button title="编辑角色" onClick={()=>edit(r)}><PencilLine/></button><button title="加入流程" className="add-role" onClick={()=>add(r.id)}><Plus/></button></div>
          <small title={describe(r,s)}>{describe(r,s)}</small><p title={r.duty}>{r.duty}</p>
        </div>)}{!visible.length && <p className="no-roles">{query?'未找到匹配的角色':'请先创建一个角色'}</p>}</div>
      </section>
    </div>
    {node && <Dialog title={byId(node.role)?.name??'节点要求'} close={()=>setNode(undefined)}>
      <p>{byId(node.role)?.duty}</p>
      <form onSubmit={e=>{e.preventDefault();patch({steps:flow.steps.map(n=>n.id===node.id?node:n)});setNode(undefined)}}>
        <label>本节点补充要求<textarea autoFocus rows={5} maxLength={2000} placeholder="仅作用于这个节点，不改变角色本身" value={node.note} onChange={e=>setNode({...node,note:e.target.value})}/></label>
        <footer><button type="button" onClick={()=>setNode(undefined)}>取消</button><button className="new">确定</button></footer>
      </form></Dialog>}
    {editing && <RoleEditor initial={editing} close={()=>edit(undefined)} s={s} used={flows.some(f=>f.steps.some(st=>st.role===editing.id))}/>}
    {confirm && <Dialog title="删除流程？" close={()=>ask(false)}><p>将移除「{flow.name||'未命名流程'}」，角色和运行记录会保留。</p><footer><button onClick={()=>ask(false)}>取消</button><button className="danger" onClick={remove}>删除流程</button></footer></Dialog>}
  </div>
}

