import { useRef, useState, type PointerEvent } from 'react'
import { GripVertical, LayoutDashboard, Minus, PencilLine, Plus, Workflow, X } from 'lucide-react'
import type { Flow, Step, Role } from '../shared/model'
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
function levels(steps:Step[]){
  const rows:Step[][]=[]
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
  return {id:crypto.randomUUID(),role,note:'',inputs:[],x,y}
}
type Props={flow:Flow;roles:Role[];change:(steps:Step[])=>void;rename:(name:string)=>void;note:(step:Step)=>void;describe:(role:Role)=>string;toast:(text:string)=>void;example:()=>void}
export function Graph({flow,roles,change,rename,note,describe,toast,example}:Props){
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
    if(!levels(next)){toast('不能形成循环，请调整连线方向');return}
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
      <small>{steps.length} 个节点</small><button title="按依赖自动排版并缩放" disabled={!steps.length} onClick={arrange}><LayoutDashboard/>整理</button>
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
            {steps.map(to=>to.inputs.map(id=>{
              const from=steps.find(n=>n.id===id)!,p=input(to),d=curve(output(from),{...p,y:p.y-9})
              return <g key={id+'-'+to.id} className="wire-edge" onPointerDown={e=>e.stopPropagation()} onClick={()=>change(steps.map(s=>s!==to?s:{...s,inputs:s.inputs.filter(k=>k!==id)}))}>
                <title>点击删除连线</title><path d={d} className="wire-hit"/><path d={d} markerEnd="url(#tip)"/>
              </g>
            }))}
            {gesture?.kind==='wire'&&<path className="preview-edge" d={curve(output(gesture.source),gesture.end)}/>}
          </svg>
          {steps.map((n,i)=>{
            const role=roles.find(r=>r.id===n.role),final=ends.length===1&&ends[0]===n
            return <div id={'node-'+n.id} data-node={n.id} key={n.id} className={'graph-node'+(final?' final':'')+(source===n.id?' selected':'')}
              style={{left:n.x,top:n.y,width:W,height:H}}
              onPointerDown={e=>{
                if((e.target as Element).closest('button')){e.stopPropagation();return}
                if(source){e.stopPropagation();connect(source,n.id);return}
                const p=point(e);begin(e,{kind:'move',id:n.id,offset:{x:p.x-n.x,y:p.y-n.y}})
              }}>
              <button title="输入 · 接收上游结果" className="port in" onClick={()=>source?connect(source,n.id):toast('从上游节点底部圆点拖到这里')}/>
              <div className="node-head"><GripVertical/>{role&&<AgentIcon agent={role.agent} size={18}/>}<strong title={role?.name}>{role?.name??'角色已删除'}</strong>
                <button title="节点补充要求" onClick={()=>note(n)}><PencilLine/></button><button title="删除节点" onClick={()=>remove(n.id)}><X/></button></div>
              <small title={role&&describe(role)}>{role&&describe(role)}</small>
              <div className="node-foot"><span>#{i+1}</span>{n.note&&<span title={n.note}>有备注</span>}<em>{final?'最终答复':n.inputs.length>1?`汇合 ${n.inputs.length} 路`:n.inputs.length?'接收结果':'接收问题'}</em></div>
              <button title="输出 · 拖到下游节点" className="port out" onPointerDown={e=>begin(e,{kind:'wire',source:n,end:point(e)})}/>
            </div>
          })}
        </div>
      </div>
      {!steps.length && <div className="canvas-empty"><Workflow/><strong>把角色拖到画布上</strong><span>从底部圆点拖到下一个节点，建立连接</span>
        {roles.length>=3 && <button className="outline" onClick={example}>用前三个角色创建并行示例</button>}
      </div>}
    </div>
    <div className="canvas-foot"><small title="起点同时接收问题，汇合节点等待上游全部完成。点击连线可移除。">{source?'点击下游节点完成连接':ends.length>1?`还剩 ${ends.length} 个出口，请连到同一答复节点`:'从底部拖线 · 点击连线删除 · 无依赖节点并行'}</small>
      <button title="缩小" onClick={()=>scale(Math.max(.4,zoom-.1))}><Minus/></button><button title="还原比例" onClick={()=>scale(1)}>{Math.round(zoom*100)}%</button><button title="放大" onClick={()=>scale(Math.min(1.5,zoom+.1))}><Plus/></button>
    </div>
  </div>
}
