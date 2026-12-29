import { Check, ChevronDown, MessagesSquare, RefreshCw, Terminal } from 'lucide-react'
import { names, runtimeSource, type Mode, type Tool } from '../shared/model'
import { AgentIcon } from './Art'

const modes = ['auto','chat','cli'] as const
const labels = { auto:'自动', chat:'聊天', cli:'CLI' }
export function runtimeLabel(tool: Tool) {
  const source = runtimeSource(tool)
  return source ? labels[source] : tool.chat || tool.cli ? '需切换' : '未检测到'
}

type Props = {
  tool:Tool; mode:Mode; locked:boolean; choose:(mode:Mode)=>void
}
function Options({tool,mode,locked,choose,details}: Props & {details?:boolean}) {
  return <div className={details?'runtime-options':'runtime-tabs'} role="group" aria-label={names[tool.id]+' 接入方式'}>
    {modes.map(key=>{
      const available = key==='auto' || !!tool[key]
      const description = key==='auto' ? '优先独立 CLI，未检测到时使用桌面端。'
        : key==='chat' ? '使用桌面端内置运行时，无需另装 CLI。' : '使用独立命令行，仍在这里流式对话。'
      return <button key={key} disabled={locked||!available} aria-pressed={mode===key}
        title={available?description:'未检测到此入口'} onClick={()=>choose(key)}>
        <span>{labels[key]}{details&&<small>{available?description:key==='chat'?'未检测到支持的桌面端':'未检测到独立 CLI'}</small>}</span>
        {details && mode===key && <Check className="chosen"/>}
      </button>
    })}
  </div>
}

export function RuntimePicker(props: Props & {open:boolean; toggle:()=>void; scan:()=>void; pinned:boolean}) {
  const {tool,mode,locked,open,toggle,scan,pinned} = props
  const title = names[tool.id]+' 接入方式：'+(mode==='auto'?'自动 · ':'')+runtimeLabel(tool)
    +(pinned?'（请在主窗口切换）':locked?'（请等待该智能体任务结束）':'')
  return <div className="runtime" onClick={e=>e.stopPropagation()}>
    <button className="trigger" aria-label={title} title={title} disabled={pinned||locked} aria-expanded={open} onClick={toggle}>
      {runtimeSource(tool)==='cli'?<Terminal/>:<MessagesSquare/>}<span>{runtimeLabel(tool)}</span>{!pinned&&<ChevronDown/>}
    </button>
    {open&&!locked&&<div className="pop access-menu runtime-menu">
      <h3>{names[tool.id]} · 接入方式<button title="重新检测" onClick={scan}><RefreshCw/></button></h3>
      <Options {...props} details/>
      <p>按智能体保存，适用于所有对话和编排角色。</p>
    </div>}
  </div>
}

export function RuntimeSettings(props:Props) {
  const {tool,locked} = props
  return <div className="runtime-settings">
    <div><AgentIcon agent={tool.id}/>{names[tool.id]}<small>{locked?'执行中 · 暂不可切换':tool.path?'当前 · '+runtimeLabel(tool):runtimeLabel(tool)}</small></div>
    <Options {...props}/>
    <details open={!tool.path}>
      <summary>查看检测结果</summary>
      <p>聊天 · {tool.chat || '未检测到桌面端运行时'}</p>
      <p>CLI · {tool.cli || '未检测到独立 CLI'}</p>
    </details>
  </div>
}
