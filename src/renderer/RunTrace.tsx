import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Check, ChevronDown, Copy, GitFork, List, Network, PencilLine, Workflow } from 'lucide-react'
import { names, localStep, contextNames, type Delivery, type Action, type Message, type NodeResult, type Snapshot } from '../shared/model'
import { AgentIcon } from './Art'
import { operations, kinds } from './ControlFields'
import { levels } from './Graph'
import { label } from './ModelPicker'

type Props = { jump?:{node?:number}; flow:Snapshot; reply:Message; id:string; message:number; busy:boolean; act:(a:Action)=>Promise<boolean> }
export function needsReview(m?:Message){
  return !!m && !m.pending && !m.error && m.nodes.some(n=>n.status==='review')
}
function status(n:NodeResult, reply:Message){
  if(n.reused) return '已复用'
  return {skipped:'已跳过',waiting:reply.error?'未执行':'等待中',running:'执行中',review:'待确认',done:'已完成',failed:'失败',stopped:'已停止'}[n.status]
}
function Duration({n}:{n:NodeResult}){
  const [now,tick]=useState(Date.now)
  useEffect(()=>{
    if(n.status!=='running')return
    tick(Date.now());const t=setInterval(()=>tick(Date.now()),1000)
    return ()=>clearInterval(t)
  },[n.started,n.status])
  if(!n.started||n.reused)return null
  const ms=n.status==='running'?Math.max(0,now-n.started):n.elapsed
  return <> · {ms>=60000?`${Math.floor(ms/60000)} 分 ${Math.floor(ms%60000/1000)} 秒`:`${(ms/1000).toFixed(ms<10000?1:0)} 秒`}</>
}
export function affectedNodes(flow:Snapshot,id:string){
  const ids=new Set([id])
  for(const row of levels(flow.stages)??[])for(const s of row){
    if(s.inputs.some(i=>ids.has(i)))ids.add(s.id)
  }
  return ids
}
const W=164,H=58,DX=184,DY=99
function Usage({calls}:{calls:Delivery[]}){
  if(!calls.length)return null
  const sum=(key:'tokens'|'chars'|'saved')=>calls.reduce((total,c)=>total+(c[key]??0),0).toLocaleString()
  const reported=calls.filter(c=>c.tokens!=null).length
  const clipped=calls.filter(c=>c.shortened.length).length
  return <div className="run-usage" title="累计本轮节点执行，含打回与重试，不含复用。字符为提示文本，不含图片；去重仅计算移除的重复文字，不计截断。Token 仅汇总运行时上报值，不等于账单。">
    <span>{calls.length} 次执行 · 输入 {sum('chars')} 字符</span>
    {calls.some(c=>c.saved>0)&&<span className="saving">去重减少 {sum('saved')} 字符</span>}
    <span>{reported?'实报 '+sum('tokens')+' tokens'+(reported===calls.length?'':'（'+reported+'/'+calls.length+' 次）'):'Token 未上报'}</span>
    {!!clipped&&<span className="clipped">{clipped} 次有省略</span>}
  </div>
}
function DeliveryLog({node}:{node:NodeResult}){
  const calls=node.deliveries
  if(node.reused||!calls?.length)return null
  const last=calls[calls.length-1]
  return <details className="run-context">
    <summary>实际交接 · {contextNames[last.mode]} · {last.sources.length} 路上游 · {last.history} 轮历史{last.shortened.length>0&&<span className="clipped"> · 有省略</span>}</summary>
    {calls.map((c,i)=><div key={i}>
      第 {i+1} 次 · {contextNames[c.mode]} · {c.chars.toLocaleString()} 字符 · 去重减少 {c.saved.toLocaleString()} 字符 · {c.tokens==null?'Token 未上报':c.tokens.toLocaleString()+' tokens'}
      <br/>实际来源：{c.sources.map(n=>'#'+n).join('、')||'无上游'} · {c.history} 轮历史
      <br/>{c.shortened.length?<span className="clipped">已省略部分内容：{c.shortened.map(t=>t.trim().replaceAll('---','').trim()).join('、')}</span>:'所选内容未截断'}
    </div>)}
  </details>
}
function RunMap({flow,reply,selected,select,list,writing}:{writing:boolean;flow:Snapshot;reply:Message;selected:number;select:(i:number)=>void;list:boolean}){
  const rows=levels(flow.stages)??[]
  const widest=Math.max(1,...rows.map(r=>r.length))
  const width=DX*widest+16,height=DY*rows.length-10
  const points=flow.stages.map(s=>{
    const r=rows.findIndex(row=>row.includes(s)),row=rows[r]
    return {x:18+DX*((widest-row.length)/2+row.indexOf(s)),y:15+DY*r,r}
  })
  const viewport=useRef<HTMLDivElement>(null)
  useEffect(()=>{
    const v=viewport.current, el=v?.querySelector<HTMLElement>('[aria-pressed=true]')
    if(!v||!el)return
    const b=el.getBoundingClientRect(),p=v.getBoundingClientRect()
    if(b.top<p.top||b.bottom>p.bottom)v.scrollTop+=b.top-p.top-(v.clientHeight-b.height)/2
    if(b.left<p.left||b.right>p.right)v.scrollLeft+=b.left-p.left-(v.clientWidth-b.width)/2
  },[selected,list])
  return <div className={'run-viewport'+(list?' as-list':'')} ref={viewport}>
    <div className="run-canvas" style={list?{}:{width,height}}>
      {!list&&<svg width={width} height={height} aria-hidden="true">
        {flow.stages.flatMap((s,i)=>s.inputs.map(id=>{
          const j=flow.stages.findIndex(k=>k.id===id),a=points[j],b=points[i]
          const x=a.x+W/2,y=a.y+H,u=b.x+W/2,v=b.y-5
          const track=x<width/2?8:width-8
          const d=b.r===a.r+1?`M${x} ${y} C${x} ${y+23} ${u} ${v-23} ${u} ${v}`:
            `M${x} ${y} v13 H${track} V${v-13} H${u} V${v}`
          return <g key={i+':'+j} className={reply.nodes[i].status==='skipped'||(reply.nodes[j].selected?.length&&!reply.nodes[j].selected.includes(s.id))?'skipped':reply.nodes[j].status}><path d={d}/><path d={`M${u-3} ${v-3} l3 4 3 -4`}/></g>
        }))}
      </svg>}
      {flow.stages.map((s,i)=>{
        const n=reply.nodes[i],p=points[i]
        return <button key={s.id} className={'run-card '+n.status} disabled={writing&&i!==selected} aria-pressed={selected===i} title={s.role.name}
          style={list?{}:{left:p.x,top:p.y,width:W,height:H}} onClick={()=>select(i)}>
          {localStep(s)?<Workflow/>:<AgentIcon agent={s.role.agent} size={17}/>}<strong>{i+1} · {s.role.name}</strong>
          <small>{n.attempts?.length?`修订 ${n.attempts.length} · `:''}{status(n,reply)}<Duration n={n}/></small>
        </button>
      })}
    </div>
  </div>
}
function Inspector({flow,reply,id,message,busy,act,index,setWriting}:Props & {index:number;setWriting:(v:boolean)=>void}){
  const [mode,changeMode]=useState<'read'|'edit'|'cancel'|'fork'>('read')
  function setMode(m:typeof mode){changeMode(m);setWriting(m==='edit'||m==='fork')}
  const [draft,edit]=useState(''),[sending,lock]=useState(false),[copied,copy]=useState(false)
  const stage=flow.stages[index],role=stage.role,n=reply.nodes[index]
  const output = useRef<HTMLDivElement>(null)
  const follow = useRef(true)
  useLayoutEffect(()=>{
    const el=output.current
    if(el && n.status==='running' && follow.current) el.scrollTop=el.scrollHeight
  },[n.text,n.status])
  const affected=affectedNodes(flow,stage.id)
  const reuse=flow.stages.filter((s,i)=>!affected.has(s.id)&&reply.nodes[i].status==='done').length
  const control=stage.control??{kind:'task'}
  const route=(id:string)=>{const i=flow.stages.findIndex(s=>s.id===id);return '#'+(i+1)+' '+flow.stages[i]?.role.name}
  const final=affected.size===1,ready=needsReview(reply)&&n.status==='review'
  const disabled=busy||sending
  async function submit(action:Action){
    if(disabled)return
    lock(true)
    try{if(await act(action))setMode('read')}finally{lock(false)}
  }
  function approve(){
    void submit({type:'decide',id,node:stage.id,turn:reply.progress.started,decision:'approve',text:mode==='edit'?draft:undefined})
  }
  return <section className="run-inspector">
    <div className="run-meta"><strong title={role.name}>{role.name}</strong><small>{control.kind==='merge'?kinds.merge:control.kind==='condition'?'本地规则 · '+operations[control.op]+'「'+control.value+'」':<>{control.kind!=='task'&&kinds[control.kind]+' · '}{names[role.agent]} · {role.selection.model??'默认模型'} · {label(role.selection.effort??'自动')}{n.input_chars?` · 提示词文本约 ${n.input_chars.toLocaleString()} 字符` : ''}</>}</small>
      {n.text&&<button title="复制节点结果" onClick={async()=>{await navigator.clipboard.writeText(n.text);copy(true);setTimeout(()=>copy(false),1400)}}>{copied?<Check/>:<Copy/>}</button>}
    </div>
    <DeliveryLog node={n}/>
    {n.decision&&<div className="route-decision">{n.decision}{!!n.selected?.length&&' → '+n.selected.map(route).join('、')}</div>}
    {n.status==='skipped'&&<div className="route-decision">此分支未选中，没有调用智能体。</div>}
    {control.kind==='revision'&&<div className="route-decision">打回至 {route(control.target)} · {n.attempts?.length??0}/{control.limit} 次</div>}
    {n.attempts?.map((a,i)=><details className="run-context revision-log" key={i}><summary>第 {i+1} 次打回 · 查看修改意见和上一版</summary><div>评审意见：{a.feedback}</div><div>{a.text}</div></details>)}
    <details className="run-context"><summary>职责与输入 · {stage.inputs.length?'接收 '+stage.inputs.map(i=>'#'+(flow.stages.findIndex(p=>p.id===i)+1)).join('、'):'接收问题'}{final?' · 最终答复':''}{stage.review?' · 需确认':''}</summary>
      <div>{role.duty}</div>{!localStep(stage)&&stage.note&&<div>节点要求：{stage.note}</div>}{n.instruction&&<div>重跑要求：{n.instruction}</div>}
      {stage.inputs.map(k=>{const j=flow.stages.findIndex(s=>s.id===k);return <details key={k}><summary>#{j+1} {flow.stages[j].role.name}</summary><div>{reply.nodes[j].status==='done'?reply.nodes[j].text:reply.nodes[j].status==='skipped'?'已跳过':'尚未交付'}</div></details>})}
    </details>
    {n.error&&<div className="error">{n.error}</div>}
    {mode==='edit'?<textarea aria-label="修改节点结果" rows={6} value={draft} onChange={e=>edit(e.target.value)} autoFocus/>:
      n.text?<div ref={output} className="run-output" aria-busy={n.status==='running'}
        onScroll={({currentTarget:el})=>{ follow.current=el.scrollHeight-el.scrollTop-el.clientHeight<48 }}>{n.text}</div>:<small>{n.status==='running'?'等待智能体返回公开结果…':n.status==='waiting'?'等待上游结果或执行空位':'暂无输出'}</small>}
    {n.original!=null&&<details className="run-context"><summary>已人工修改 · 查看原始结果</summary><div>{n.original}</div></details>}
    {ready&&<div className="run-actions">
      {mode==='cancel'?<><span>结束后将停止本轮所有等待中的节点。</span><button onClick={()=>setMode('read')}>返回</button><button disabled={disabled} className="end-turn" onClick={()=>submit({type:'decide',id,node:stage.id,turn:reply.progress.started,decision:'cancel'})}>确认结束</button></>:
        <>{mode==='edit'?<button onClick={()=>setMode('read')}>放弃修改</button>:<><button onClick={()=>setMode('cancel')}>结束本轮</button><button onClick={()=>{edit(n.text);setMode('edit')}}><PencilLine/>修改结果</button></>}
        <button className="run-primary" disabled={disabled||(mode==='edit'&&!draft.trim())} onClick={approve}><Check/>{final?'确认最终答复':'确认并继续'}</button></>}
    </div>}
    {!globalThis.window?.tideChat&&n.status==='done'&&!localStep(stage)&&!reply.pending&&!reply.error&&reply.nodes.every(r=>r.status==='done'||r.status==='skipped')&&<div className="run-actions">
      {mode==='fork'?<><span>另开对话，保留原记录。将重新调度 {affected.size} 个节点，复用 {reuse} 个结果，并沿用本轮附件。</span>
        <textarea aria-label="重跑补充要求" autoFocus value={draft} maxLength={2000} rows={2} placeholder="只给当前角色的补充要求（可选）" onChange={e=>edit(e.target.value)}/>
        <button onClick={()=>setMode('read')}>取消</button><button disabled={disabled} className="run-primary" onClick={()=>submit({type:'fork',id,message,node:stage.id,instruction:draft})}><GitFork/>新建分支并运行</button></>:
        <button disabled={disabled} onClick={()=>{edit(n.instruction||'');setMode('fork')}}><GitFork/>从此节点重跑</button>}
    </div>}
  </section>
}
export function RunTrace(props:Props){
  const {flow,reply,busy}=props
  const [expanded,expand]=useState<boolean>(),[list,setList]=useState(false)
  const [writing,setWriting]=useState(false)
  const [focus,pick]=useState<{key:string;i:number}>()
  const done=reply.nodes.filter(n=>n.status==='done').length
  const skipped=reply.nodes.filter(n=>n.status==='skipped').length
  const running=reply.nodes.filter(n=>n.status==='running').length
  const reviews=reply.nodes.filter(n=>n.status==='review').length
  const key=reply.nodes.map(n=>n.status==='review'?'1':'0').join('')+!!reply.pending
  const paused=needsReview(reply)
  useEffect(()=>setWriting(false),[key])
  useLayoutEffect(()=>{
    const node=props.jump?.node
    if(!writing&&node!=null&&reply.nodes[node]){
      expand(true);pick({key,i:node})
    }
  },[props.jump])
  const visible=expanded??!!(reply.pending||reply.error||paused)
  const preferred=reply.nodes.findIndex(n=>n.status===(paused?'review':reply.error?'failed':'running'))
  const selected=focus?.key===key?focus.i:preferred>=0?preferred:Math.max(0,flow.stages.findIndex(s=>!flow.stages.some(t=>t.inputs.includes(s.id))))
  if(!reply.nodes.length||reply.nodes.length!==flow.stages.length)return null
  return <div className="trace">
    <button className="trace-head" aria-expanded={visible} disabled={writing} onClick={()=>expand(!visible)}>
      <Workflow/><strong>{flow.name}</strong><small>{done} / {reply.nodes.length-skipped} 完成{skipped>0&&' · 跳过 '+skipped}{running>1?` · ${running} 个并行`:''}{paused&&<span className="gate-badge"> · {reviews} 待确认</span>}</small><ChevronDown/>
    </button>
    <div className="run-meter"><div style={{width:((done+skipped)/reply.nodes.length*100)+'%'}}/></div>
    <Usage calls={reply.nodes.flatMap(n=>n.reused?[]:n.deliveries??[])}/>
    {visible&&<>
      <div className="run-bar"><span>{writing?'请先提交或取消本次编辑':paused?(busy?'其他任务完成后可确认':'请检查待确认的节点结果'):reviews&&reply.pending?'其他分支结束后可确认':'选择节点查看输入与结果'}</span>
        {paused&&!writing&&<button className="gate-badge" onClick={()=>pick({key,i:preferred})}>定位待确认</button>}
        <button aria-pressed={!list} title="执行图" onClick={()=>setList(false)}><Network/></button><button aria-pressed={list} title="节点列表" onClick={()=>setList(true)}><List/></button></div>
      <RunMap flow={flow} reply={reply} list={list} selected={selected} select={i=>pick({key,i})} writing={writing}/>
      <Inspector key={selected+':'+reply.nodes[selected].status} index={selected} setWriting={setWriting} {...props}/>
    </>}
  </div>
}
