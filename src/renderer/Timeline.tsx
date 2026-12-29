import { useEffect, useState } from 'react'
import { Check, ChevronDown, Circle, CircleAlert, Clock3, LoaderCircle, Terminal, MessageSquareText, ListChecks } from 'lucide-react'
import type {Message} from '../shared/model'

function duration(ms:number){
  const sec=Math.floor(Math.max(0,ms)/1000)
  return sec>=60?`${Math.floor(sec/60)} 分 ${sec%60} 秒`:`${sec} 秒`
}
function Clock({m}:{m:Message}){
  const [now,tick]=useState(Date.now)
  useEffect(()=>{
    if(!m.pending)return
    const timer=window.setInterval(()=>tick(Date.now()),1000)
    return ()=>window.clearInterval(timer)
  },[m.pending])
  return <small><Clock3/>{duration(m.pending?now-m.progress.started:m.progress.elapsed)}</small>
}
export function Timeline({m,status}:{m:Message;status?:string}){
  const [open,setOpen]=useState<boolean>()
  const {started,events,plan,tokens,context}=m.progress
  const failedWrite=events.some(e=>e.title==='写入文件'&&e.state==='failed')
  const expanded=open??!!(m.pending||m.error||failedWrite)
  const hasDetails=events.length+plan.length>0
  if(!started&&!hasDetails)return null
  const done=plan.filter(p=>p.status==='completed').length
  const busy=events.filter(e=>e.state==='running').length
  const summary=m.pending?(status||'正在连接…'):m.error?'本轮未完成':failedWrite?'有文件写入失败':'已完成'
  return <div className={'timeline'+(m.pending?' live':'')}>
    <button className="timeline-toggle" disabled={!hasDetails} aria-expanded={expanded&&hasDetails} onClick={()=>setOpen(!expanded)}>
      {m.pending?<LoaderCircle className="spin"/>:m.error||failedWrite?<CircleAlert/>:<Check/>}<span>{summary}</span>
      {hasDetails&&<small>{events.length>0&&`${events.length} 条动态 `}{plan.length>0&&`· 计划 ${done}/${plan.length}`}</small>}
      <Clock m={m}/>
      {!!tokens && <small className="usage" title={'上报的最近一次模型调用 token 数'+(context?' · 上下文窗口 '+context.toLocaleString():'')}>{tokens.toLocaleString()} tokens</small>}
      {hasDetails&&<ChevronDown/>}
    </button>
    {expanded&&hasDetails&&<div className="timeline-body">
      {!!plan.length&&<div className="live-plan"><strong><ListChecks/>任务计划</strong>{plan.map((p,i)=><div className={p.status} key={i}>
        {p.status==='completed'?<Check/>:m.pending&&p.status==='inProgress'?<LoaderCircle className="spin"/>:<Circle/>}{p.step}
      </div>)}</div>}
      {events.map(e=><div className={'activity '+e.state+' '+e.kind} key={e.id}>
        {e.kind==='note'?<MessageSquareText/>:<Terminal/>}
        <div>{e.kind==='note'?e.detail||'正在更新进度…':<>{e.title} <span>{e.detail}</span></>}</div>
        {e.kind==='tool'&&<small>{{running:'执行中',done:'完成',failed:'失败',stopped:'中断'}[e.state]}</small>}
      </div>)}
    </div>}
    {m.pending&&!m.text&&!busy&&!events.length&&!plan.length&&<div className="waiting-line"/>}
  </div>
}
