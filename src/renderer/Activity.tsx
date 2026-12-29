import {useState,useEffect,useMemo} from 'react'
import {ArrowUp,BarChart3,BookOpen,FileDiff,Pause,Play,RotateCcw,X,Bell} from 'lucide-react'
import type {Action,State,Chat,Review,Preview,Project} from '../shared/model'
import {lineDiff,usage,type Dimension} from './activityStats'

const count=(n:number)=>n.toLocaleString()
const kinds={added:'新增',modified:'修改',deleted:'删除',unknown:'原状态未知'}
const date=(time:number)=>new Date(time).toLocaleString('zh-CN',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit',second:'2-digit'})
type Act=(a:Action)=>Promise<boolean>
export function Queue({chat,act,waiting}:{chat:Chat;act:Act;waiting:boolean}){
  const list=chat.queue
  if(!list?.length)return null
  const paused=!!chat.hold
  return <div className="pending-list">
    <div><strong>排队 {list.length}</strong><span title={chat.hold??''}>{waiting?'等待人工确认':chat.hold||'本轮成功后按顺序发送'}</span>
      <button disabled={paused&&waiting} onClick={()=>act({type:'queue',id:chat.id,key:list[0].key,op:paused?'resume':'pause'})}>{paused?<Play/>:<Pause/>}{paused?'继续队列':'暂停'}</button>
    </div>
    {list.map((q,i)=><div key={q.key}><small>{i+1}</small><span title={[q.text,...q.files.map(f=>f.name)].join('\n')}>{q.text}</span>
      {!!q.files.length&&<small>{q.files.length} 附件</small>}
      {!!i&&<button title="上移" onClick={()=>act({type:'queue',id:chat.id,key:q.key,op:'up'})}><ArrowUp/></button>}
      <button title="移除排队消息" onClick={()=>act({type:'queue',id:chat.id,key:q.key,op:'remove'})}><X/></button>
    </div>)}
  </div>
}

function Diff({project,review,index}:{project:string;review:Review;index:number}){
  const [view,setView]=useState<Preview>()
  const [err,error]=useState('')
  const [mode,setMode]=useState<'diff'|'before'|'after'>('diff')
  useEffect(()=>{
    let live=true
    window.tide.previewChange(project,review.key,index).then(v=>{if(live)setView(v)},e=>{if(live)error(String(e))})
    return ()=>{live=false}
  },[project,review.key,index])
  const diff=useMemo(()=>view&&!view.binary?lineDiff(view.before,view.after):null,[view])
  if(!view)return <p>{err||'正在读取本机快照…'}</p>
  if(!diff)return <p>二进制或非 UTF-8 文件，仅支持按原始字节恢复。</p>
  const unknown=review.changes[index].kind==='unknown'
  return <>
    <div className="activity-bar">{(['diff','before','after'] as const).map((v,i)=><button key={v} disabled={v==='before'&&unknown} aria-pressed={v===mode} onClick={()=>setMode(v)}>{['行差异','执行前','执行后'][i]}</button>)}
      {(diff.clipped||unknown)&&<small>{unknown?'无法验证之前的内容':'差异已节选，可切换查看全文'}</small>}
    </div>
    <pre className="code-diff">{mode!=='diff'?view[mode]??'文件不存在':diff.result.length?diff.result.map((r,i)=><span key={i} className={r.kind==='+'?'gain':r.kind==='-'?'loss':''}>{r.text}</span>):'空文件'}</pre>
  </>
}

function Changes({s,initial}:{s:State;initial?:string}){
  const [key,choose]=useState(initial)
  const list=s.chats.filter(c=>c.cwd.toLowerCase()===s.cwd.toLowerCase()).flatMap(c=>(c.reviews??[]).map(r=>({r,title:c.title}))).sort((a,b)=>b.r.time-a.r.time)
  const r=(list.find(item=>item.r.key===key)??list[0])?.r
  const project=s.projects.find(p=>p.path.toLowerCase()===s.cwd.toLowerCase())
  const busy=s.chats.some(c=>s.runs?.[c.id]&&c.cwd.toLowerCase()===s.cwd.toLowerCase())
  return <>
    <p>工作区读写时自动对比任务前后，可能包含同期手动编辑。忽略点开头的文件、链接、常见依赖及构建目录等。每个文件 ≤ 1 MiB，每次扫描 ≤ 12 MiB / 2500 个文件。全局保留最近 30 份以内，合计 ≤ 128 MiB。</p>
    {project?.access!=='workspace-write'&&<p className="caution">当前为只读，切换到工作区读写后才能创建快照和回滚。</p>}
    {!r?<div className="activity-empty">此项目暂无快照</div>:<>
      <select aria-label="选择任务快照" value={r.key} onChange={e=>choose(e.target.value)}>
        {list.map(({r,title})=><option key={r.key} value={r.key}>{date(r.time)} · {title} · 第 {Math.ceil(r.message/2)} 轮 · {r.changes.length} 个文件</option>)}
      </select>
      <ReviewBody key={r.key} r={r} project={s.cwd} writable={!busy&&!window.tideChat&&project?.access==='workspace-write'}/>
    </>}
  </>
}

function ReviewBody({r,project,writable}:{r:Review;project:string;writable:boolean}){
  const [idx,set]=useState(0)
  const [confirm,ask]=useState<'one'|'all'>()
  const [msg,show]=useState('')
  const [saving,lock]=useState(false)
  const change=r.changes[idx]
  const left=r.changes.filter(c=>!c.restored)
  const blocked=!writable||r.overlap||!r.size
  async function rollback(){
    lock(true)
    try{
      await window.tide.act({type:'rollback',key:r.key,path:project,index:confirm==='all'?null:idx})
      show('回滚完成。请在下一轮提醒智能体重新读取文件。')
    }catch(e){show(String(e))}finally{lock(false);ask(undefined)}
  }
  return <>
    {r.partial&&<p className="caution">本次扫描不完整，未记录的文件不会被恢复。</p>}
    {r.overlap&&<p className="caution">检测到工作区任务重叠，快照仅供审查。</p>}
    {!change?<div className="activity-empty">扫描范围内未发现文件变更</div>:!r.size?<p>快照保存失败，无法回滚。</p>:<>
      <div className="review-grid">
        <div className="review-paths">{r.changes.map((c,i)=><button disabled={saving} key={i} aria-pressed={i===idx} onClick={()=>{set(i);ask(undefined);show('')}}>
          <small className={c.kind}>{c.restored?'已恢复':kinds[c.kind]}</small><span>{c.path}</span>
        </button>)}</div>
        <div className="review-content"><Diff key={idx} project={project} review={r} index={idx}/></div>
      </div>
      {msg&&<p role="status">{msg}</p>}
      {confirm?<div className="restore-confirm">
        <p>确定恢复{confirm==='one'?change.path:'这 '+left.length+' 个文件'}到执行前？会删除本轮新增文件，覆盖修改并重建已删文件。请确认不含你同期的手动修改。不会撤销对话、目录或外部操作。</p>
        <footer><button disabled={saving} onClick={()=>ask(undefined)}>取消</button><button className="danger" disabled={blocked||saving} onClick={rollback}>确认回滚</button></footer>
      </div>:<footer>
        {!writable&&<small>请在主窗口结束任务并开启读写</small>}
        <button disabled={blocked||change.restored||change.kind==='unknown'} onClick={()=>ask('one')}>恢复当前文件</button>
        <button className="danger" disabled={blocked||!left.length||left.some(c=>c.kind==='unknown')} onClick={()=>ask('all')}><RotateCcw/>全部回滚 · {left.length}</button>
      </footer>}
    </>}
  </>
}

function Memory({p,busy}:{p:Project;busy:boolean}){
  const [text,edit]=useState(p.memory??'')
  const [prev,baseline]=useState(p.memory??'')
  const [muted,mute]=useState(!!p.muted)
  const [msg,show]=useState('')
  async function save(){
    try{
      await window.tide.act({type:'memory',path:p.path,text,muted,previous:prev})
      baseline(text.trim());edit(text.trim());show('已保存 · 从下一次发送生效')
    }catch(e){show(String(e))}
  }
  return <>
    <label><input type="checkbox" checked={!muted} onChange={()=>{mute(!muted);show('')}}/>启用此项目的记忆</label>
    <p>仅保存在本机，启用后随普通消息和编排角色任务发送给所选模型。单独发送「记住：用中文回复」或「项目规范：使用 Rust」可自动追加一条短规则。请勿填写密钥或个人隐私。</p>
    <textarea aria-label="项目长期记忆" maxLength={2000} placeholder="每行一条项目规范或偏好…" value={text} onChange={e=>{edit(e.target.value);show('')}}/>
    <div className="activity-bar"><small>{text.length} / 2000</small><button onClick={()=>{edit('');show('保存后清空')}}>清空</button></div>
    <footer><p role="status">{busy?'本项目执行中，结束后可保存':msg}</p><button disabled={busy} className="new" onClick={save}>保存记忆</button></footer>
  </>
}

function Usage({s}:{s:State}){
  const [by,group]=useState<Dimension>('project')
  const [days,range]=useState(0)
  const [local,filter]=useState(false)
  const rows=usage(s.chats,by,days?Date.now()-days*86400000:0,local?s.cwd:undefined)
  const sum=rows.reduce((a,b)=>a+b.tokens,0)
  const missing=rows.reduce((a,b)=>a+b.missing,0)
  const calls=rows.reduce((a,b)=>a+b.calls,0)
  return <>
    <div className="activity-bar">
      {(['project','model','role'] as const).map((key,i)=><button key={key} aria-pressed={by===key} onClick={()=>group(key)}>{['按项目','按模型','按角色'][i]}</button>)}
      <label><input type="checkbox" checked={local} onChange={()=>filter(!local)}/>仅本项目</label>
      <select aria-label="统计时间范围" value={days} onChange={e=>range(+e.target.value)}>{[0,1,7,30].map(n=><option key={n} value={n}>{n?'近 '+n+' 天':'全部时间'}</option>)}</select>
    </div>
    <section className="usage-total"><div><strong>{calls>missing?count(sum):'—'}</strong> tokens</div><span>已上报 {calls-missing} / {calls} 次执行</span></section>
    <div className="usage-rows">{rows.map(r=><div key={r.name}>
      <div><span>{r.name}</span><small>{r.calls} 次{r.missing?' · '+r.missing+' 次未知':''}</small><strong>{r.calls===r.missing?'—':count(r.tokens)}</strong></div>
      <div><i style={{width:(sum?r.tokens/sum*100:0)+'%'}}/></div>
    </div>)}</div>
    <p>仅统计当前项目列表内已结束的普通轮次与模型节点执行（含重试）。按运行时上报值合计，未上报及旧版缺失值不计；分支复用与本地节点不重复计算。不是账单。</p>
  </>
}

export function Activity({s,initial}:{s:State;initial?:string}){
  const [tab,choose]=useState(0)
  const p=s.projects.find(p=>p.path.toLowerCase()===s.cwd.toLowerCase())
  const busy=s.chats.some(c=>s.runs?.[c.id]&&c.cwd.toLowerCase()===s.cwd.toLowerCase())
  return <div className="activity-panel">
    <div className="activity-bar tabs">{[FileDiff,BarChart3,...(window.tideChat?[]:[BookOpen])].map((Icon,i)=><button key={i} aria-pressed={tab===i} onClick={()=>choose(i)}><Icon/>{['变更与回滚','Token 用量','项目记忆'][i]}</button>)}</div>
    {tab===0?<Changes s={s} initial={initial}/>:tab===1?<Usage s={s}/>:p&&<Memory p={p} busy={busy}/>}
  </div>
}

export function Notice(){
  const go=(dismiss:boolean)=>window.__TAURI__.core.invoke('open_notice',{dismiss})
  return <div className="desktop-card"><button onClick={()=>go(false)}><Bell/><span>Tide · {window.tideNotice}<small>点击返回 Tide</small></span></button><button aria-label="关闭提醒" onClick={()=>go(true)}><X/></button></div>
}
