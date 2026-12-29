import { useRef, useState, type PointerEvent } from 'react'
import { GripVertical, LayoutDashboard, Minus, PencilLine, Plus, Workflow, X } from 'lucide-react'
import type { ContextMode, Flow, Step, Role } from '../shared/model'
import { kinds, operations } from './ControlFields'
import { AgentIcon } from './Art'

const W=232, H=112, dx=278, dy=186
type Point={x:number;y:number}
type Gesture = {kind:'move';id:string;offset:Point} | {kind:'wire';source:Step;end:Point} | {kind:'pan';offset:Point}
const clamp=(v:number)=>Math.max(16,Math.min(20000,Math.round(v)))
function curve(a:Point,b:Point){
  const bend=Math.max(38,Math.abs(b.y-a.y)*.52)
  return `M${a.x},${a.y} C${a.x},${a.y+bend} ${b.x},${b.y-bend} ${b.x},${b.y}`
}
const output=(n:Point)=>({x:n.x+W/2,y:n.y+H})
const input=(n:Point)=>({x:n.x+W/2,y:n.y})
export function levels<T extends Pick<Step,'id'|'inputs'>>(steps:T[]){
  const rows:T[][]=[]
  const placed=new Set<string>()
  while(placed.size<steps.length){
    const ready=steps.filter(n=>!placed.has(n.id)&&n.inputs.every(id=>placed.has(id)))
    if(!ready.length) return null
    rows.push(ready);ready.forEach(n=>placed.add(n.id))
  }
  return rows
}
export function layout(steps:Step[]){
  const rows=levels(steps)??[]
  const count=Math.max(1,...rows.map(r=>r.length))
  return steps.map(n=>{
    const i=rows.findIndex(r=>r.includes(n)),row=rows[i]
    return {...n,x:32+dx*((count-row.length)/2+row.indexOf(n)),y:40+i*dy}
  })
}
export function createStep(steps:Step[],role:string,at?:Point):Step{
  let x=clamp(at?at.x-W/2:32),y=clamp(at?at.y-H/2:40)
  if(!at) while(steps.some(s=>Math.abs(x-s.x)<W+8&&Math.abs(y-s.y)<H+12)){
    if(x===32)x+=dx;else{x=32;y+=dy}
  }
  return {id:crypto.randomUUID(),role,control:{kind:'task'},note:'',review:false,inputs:[],include_question:false,include_history:false,include_attachments:false,exclude_history:false,exclude_attachments:false,x,y}
}
type Props={flow:Flow;roles:Role[];change:(steps:Step[])=>void;rename:(name:string)=>void;contextMode:(mode:ContextMode)=>void;note:(step:Step)=>void;describe:(role:Role)=>string;toast:(text:string)=>void;example:(kind?:string)=>void}
export function Graph({flow,roles,change,rename,contextMode,note,describe,toast,example}:Props){
  const viewport=useRef<HTMLDivElement>(null)
  const scene=useRef<HTMLDivElement>(null)
  const [zoom,scale]=useState(1)
  const [gesture,drag]=useState<Gesture>()
  const [source,select]=useState<string>()
  const {steps}=flow
  const ends=steps.filter(n=>!steps.some(s=>s.inputs.includes(n.id)))
  const width=Math.max(0,...steps.map(s=>s.x+W+70)),height=Math.max(0,...steps.map(s=>s.y+H+100))
  const point=(e:{clientX:number;clientY:number})=>{
    const r=scene.current!.getBoundingClientRect()
    return {x:(e.clientX-r.left)/zoom,y:(e.clientY-r.top)/zoom}
  }
  function begin(e:PointerEvent,g:Gesture){
    if(e.button!==0)return
    e.stopPropagation();e.preventDefault();scene.current!.setPointerCapture(e.pointerId);drag(g);select(undefined)
  }
  function move(e:PointerEvent){
    if(!gesture)return
    const p=point(e)
    if(gesture.kind==='wire') drag({...gesture,end:p})
    else if(gesture.kind==='pan') viewport.current?.scrollTo(gesture.offset.x-e.clientX,gesture.offset.y-e.clientY)
    else change(steps.map(s=>s.id!==gesture.id?s:{...s,x:clamp(p.x-gesture.offset.x),y:clamp(p.y-gesture.offset.y)}))
  }
  function connect(from:string,to:string){
    select(undefined)
    if(from===to){toast('不能连接节点自身');return}
    const next=steps.map(n=>n.id!==to || n.inputs.includes(from)?n:{...n,inputs:[...n.inputs,from]})
    if(!levels(next)){toast('不要画反向连线。请在评审节点设置中选择「自动评审」和打回目标。');return}
    change(next)
  }
  function end(e:PointerEvent){
    if(gesture?.kind==='wire'){
      const target=document.elementFromPoint(e.clientX,e.clientY)?.closest<HTMLElement>('[data-node]')?.dataset.node
      if(target && target!==gesture.source.id)connect(gesture.source.id,target)
      else if(target)select(gesture.source.id)
    }
    drag(undefined)
  }
  function remove(id:string){
    select(undefined);change(steps.filter(s=>s.id!==id).map(s=>({...s,inputs:s.inputs.filter(p=>p!==id)})))
  }
  function arrange(){
    const next=layout(steps);change(next)
    const v=viewport.current!
    scale(Math.max(.4,Math.min(1,(v.clientWidth-8)/Math.max(...next.map(s=>s.x+W+30)),(v.clientHeight-8)/Math.max(...next.map(s=>s.y+H+40)))))
    v.scrollTo(0,0)
  }
  return <div className="board">
    <div className="flow-name"><input aria-label="流程名称" placeholder="输入编排名称" maxLength={50} value={flow.name} onChange={e=>rename(e.target.value)}/>
      <small>{steps.length} 个节点</small>
      <label className="context-policy" title="无损去重：各节点收到本轮问题，所选内容只去重不截断，超过 12 万字符会停止。其余策略按字符限制。">
        上下文<select aria-label="上下文策略" value={flow.context_mode??'economy'} onChange={e=>contextMode(e.target.value as ContextMode)}>
          <option value="smart">无损去重</option><option value="economy">精简 · 共 12k 字</option><option value="balanced">均衡 · 共 32k 字</option><option value="full">长文 · 共 100k 字</option>
        </select>
      </label>
      <button title="按依赖自动排版并缩放" disabled={!steps.length} onClick={arrange}><LayoutDashboard/>整理</button>
    </div>
    <div className="viewport" ref={viewport} onDragOver={e=>{e.preventDefault();e.dataTransfer.dropEffect='copy'}} onDrop={e=>{
      e.preventDefault();const role=e.dataTransfer.getData('tide/role')
      if(!roles.some(r=>r.id===role))return
      if(steps.length>=24){toast('每个编排最多 24 个节点');return}
      change([...steps,createStep(steps,role,point(e))])
    }}>
      <div style={{width:(width+240)*zoom,height:(height+200)*zoom,minWidth:'100%',minHeight:'100%',overflow:'hidden',position:'relative'}}>
        <div className={'scene '+(gesture?.kind??'')} ref={scene} style={{transform:`scale(${zoom})`,width:`${100/zoom}%`,height:`${100/zoom}%`}}
          onPointerDown={e=>{const v=viewport.current!;begin(e,{kind:'pan',offset:{x:e.clientX+v.scrollLeft,y:e.clientY+v.scrollTop}})}}
          onPointerMove={move} onPointerUp={end} onPointerCancel={()=>drag(undefined)}>
          <svg className="edges" width="100%" height="100%">
            <defs><marker id="tip" markerWidth="6" markerHeight="6" refX="5" refY="3" orient="auto"><path d="M0 0 L6 3 L0 6" fill="#70cbb8"/></marker></defs>
            <defs><marker id="back-tip" markerWidth="6" markerHeight="6" refX="5" refY="3" orient="auto"><path d="M0 0 L6 3 L0 6" fill="#e4b576"/></marker></defs>
            {steps.map(n=>{
              const c=n.control
              if(c?.kind!=='revision')return null
              const t=steps.find(s=>s.id===c.target)
              if(!t)return null
              const x=Math.max(5,Math.min(n.x,t.x)-24)
              return <path key={n.id} className="return-edge" markerEnd="url(#back-tip)" d={'M'+n.x+' '+(n.y+H/2)+' H'+x+' V'+(t.y+H/2)+' H'+(t.x-3)}/>
            })}
            {steps.map(to=>to.inputs.map(id=>{
              const from=steps.find(n=>n.id===id)!,p=input(to),d=curve(output(from),{...p,y:p.y-9})
              const c=from.control
              const label=c?.kind==='condition'?(to.id===c.yes?'满足':to.id===c.no?'不满足':'未配置'):c?.kind==='supervisor'?'候选':''
              return <g key={id+'-'+to.id} className="wire-edge" onPointerDown={e=>e.stopPropagation()} onClick={()=>change(steps.map(s=>s!==to?s:{...s,inputs:s.inputs.filter(k=>k!==id)}))}>
                <title>点击删除连线</title><path d={d} className="wire-hit"/><path d={d} markerEnd="url(#tip)"/>{label&&<text x={p.x+18} y={p.y-16} className="wire-label">{label}</text>}
              </g>
            }))}
            {gesture?.kind==='wire'&&<path className="preview-edge" d={curve(output(gesture.source),gesture.end)}/>}
          </svg>
          {steps.map((n,i)=>{
            const role=roles.find(r=>r.id===n.role),final=ends.length===1&&ends[0]===n
            const c=n.control,local=c?.kind==='condition'||c?.kind==='merge'
            const details=c?.kind==='merge'?'原文交付 · 不调用模型':c?.kind==='condition'?operations[c.op]+'「'+c.value+'」':role&&describe(role)
            const number=(id:string)=>(steps.findIndex(n=>n.id===id)+1)||'?'
            const badge=c?.kind==='condition'?'是 → #'+number(c.yes)+' · 否 → #'+number(c.no):c?.kind==='revision'?'退回 #'+number(c.target)+' ≤ '+c.limit+' 次':c?.kind==='supervisor'?kinds.supervisor:''
            return <div id={'node-'+n.id} data-node={n.id} key={n.id} className={'graph-node'+(final?' final':'')+(source===n.id?' selected':'')}
              style={{left:n.x,top:n.y,width:W,height:H}}
              onPointerDown={e=>{
                if((e.target as Element).closest('button')){e.stopPropagation();return}
                if(source){e.stopPropagation();connect(source,n.id);return}
                const p=point(e);begin(e,{kind:'move',id:n.id,offset:{x:p.x-n.x,y:p.y-n.y}})
              }}>
              <button title="输入 · 接收上游结果" className="port in" onClick={()=>source?connect(source,n.id):toast('从上游节点底部圆点拖到这里')}/>
              <div className="node-head"><GripVertical/>{local?<Workflow/>:role&&<AgentIcon agent={role.agent} size={18}/>}<strong title={local?kinds[c.kind]:role?.name}>{local?kinds[c.kind]:role?.name??'角色已删除'}</strong>
                <button title="节点设置 · 类型、路由与人工确认" onClick={()=>note(n)}><PencilLine/></button><button title="删除节点" onClick={()=>remove(n.id)}><X/></button></div>
              <small title={details}>{details}</small>
              <div className="node-foot"><span>#{i+1}</span>{badge&&<span className="control-badge">{badge}</span>}{n.review?<span className="gate-badge" title="输出后暂停，等待人工确认">{badge?'确认':'人工确认'}</span>:!badge&&n.note&&<span title={n.note}>有备注</span>}{(!badge||final)&&<em>{final?'最终答复':n.inputs.length>1?`汇合 ${n.inputs.length} 路`:n.inputs.length?'接收结果':'接收问题'}</em>}</div>
              <button title="输出 · 拖到下游节点" className="port out" onPointerDown={e=>begin(e,{kind:'wire',source:n,end:point(e)})}/>
            </div>
          })}
        </div>
      </div>
      {!steps.length && <div className="canvas-empty"><Workflow/><strong>把角色拖到画布上</strong><span>从底部圆点拖到下一个节点，建立连接</span>
        {roles.length>=2&&<div className="flow-samples"><button onClick={()=>example('condition')}>条件分流</button><button onClick={()=>example('supervisor')}>主管分派</button><button onClick={()=>example('revision')}>打回修改</button></div>}
        {roles.length>=2 && <div className="flow-samples">
          <button title="两个角色并行完成后，按顺序直接交付，不调用第三个模型" onClick={()=>example('merge')}>并行 · 本地合并</button>
          {roles.length>=3 && <button onClick={()=>example()}>并行 · 模型汇总</button>}
        </div>}
      </div>}
    </div>
    <div className="canvas-foot"><small title="起点同时接收问题，汇合节点等待上游全部完成。点击连线可移除。">{source?'点击下游节点完成连接':ends.length>1?`还剩 ${ends.length} 个出口，请连到同一答复节点`:'从底部拖线 · 点击连线删除 · 无依赖节点并行'}</small>
      <button title="缩小" onClick={()=>scale(Math.max(.4,zoom-.1))}><Minus/></button><button title="还原比例" onClick={()=>scale(1)}>{Math.round(zoom*100)}%</button><button title="放大" onClick={()=>scale(Math.min(1.5,zoom+.1))}><Plus/></button>
    </div>
  </div>
}
