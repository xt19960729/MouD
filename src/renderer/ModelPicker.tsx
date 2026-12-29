import { Check, ChevronDown, Gauge, PencilLine, RefreshCw } from 'lucide-react'
import { names, type Agent, type Catalog, type Selection } from '../shared/model'

const labels: Record<string, string> = {
  none: '关闭', off: '关闭', minimal: '极低', low: '低', medium: '中', high: '高', xhigh: '很高', max: '最高', ultra: '超高',
}
export const label = (value: string) => labels[value] ?? value
export type ChoicePanel = 'model' | 'effort' | 'custom'
type Props = {
  agent: Agent; catalog: Catalog | null; choice: Selection; locked: boolean
  panel: string | null; toggle: (panel: ChoicePanel) => void
  select: (choice: Selection) => void; refresh: () => void
}

export function ModelPicker({agent, catalog, choice, locked, panel, toggle, select, refresh}: Props) {
  const current = choice.model ?? catalog?.current
  const model = catalog?.models.find(m => m.id === current)
  const levels = model?.efforts ?? []
  const configured = !choice.model && catalog?.configured_effort
  const automatic = configured && levels.includes(configured) ? configured : model?.default_effort
  const level = choice.effort ?? automatic
  const unknown = !!choice.effort && !!catalog && !levels.includes(choice.effort)
  const canChoose = !!levels.length || unknown
  const modelTitle = model?.name ?? current ?? (catalog ? '默认模型' : '读取模型…')
  const reasonTitle = canChoose ? `思考程度：${level ? label(level) : '默认'}${choice.effort ? '' : '（自动）'}` : '此模型未提供可选的思考程度'
  const chooseModel = (id: string | null) => select({model:id, effort:null})
  return <>
    <div className="choice model-choice" onClick={e => e.stopPropagation()}>
      <button className="trigger" aria-label={`选择模型：${modelTitle}`} title={`模型：${modelTitle}${choice.model ? '' : '（跟随智能体）'}`}
        aria-expanded={panel==='model'} disabled={locked || !catalog} onClick={()=>toggle('model')}>
        <span>{modelTitle}</span><ChevronDown/>
      </button>
      {panel==='model' && <div className="pop choice-list models">
        <h3>{names[agent]} · 模型<button title="刷新模型列表" disabled={!catalog || catalog.refreshing} onClick={refresh}><RefreshCw/></button></h3>
        {catalog ? <>
          <button className="item" onClick={()=>chooseModel(null)}><span>跟随智能体</span><small>{catalog.current}</small>{!choice.model && <Check/>}</button>
          {catalog.refreshing ? <p role="status">正在刷新，仍可使用当前列表…</p> : catalog.notice && <p role="status">{catalog.notice}</p>}
          {catalog.models.map(m=><button key={m.id} title={m.id} className="item" onClick={()=>chooseModel(m.id)}>
            <span>{m.name ?? m.id}</span>{m.name && <small>{m.id}</small>}{choice.model===m.id && <Check/>}
          </button>)}
          <button className="item custom" onClick={()=>toggle('custom')}><PencilLine/>输入模型 ID{choice.model && !model && <Check/>}</button>
        </> : <p>正在读取本机模型…</p>}
      </div>}
    </div>
    <div className="choice effort-choice" onClick={e => e.stopPropagation()}>
      <button className={'trigger'+(unknown?' invalid':'')} title={locked?'请等待回复完成':reasonTitle} aria-label={reasonTitle}
        aria-expanded={panel==='effort'} disabled={locked || !catalog || !canChoose} onClick={()=>toggle('effort')}>
        <Gauge/><span>{unknown ? '重选档位' : level ? label(level) : '默认'}</span>{canChoose && <ChevronDown/>}
      </button>
      {panel==='effort' && <div className="pop choice-list efforts">
        <h3>思考程度</h3>
        <button className="item" onClick={()=>select({...choice,effort:null})}>自动<small>{automatic && label(automatic)}</small>{!choice.effort && <Check/>}</button>
        {levels.map(value=><button className="item" key={value} onClick={()=>select({...choice,effort:value})}>
          {label(value)}<small>{value}</small>{choice.effort===value && <Check/>}
        </button>)}
      </div>}
    </div>
  </>
}
