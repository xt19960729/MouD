import type {Control, Role, Step} from '../shared/model'

export const operations={contains:'包含',excludes:'不包含',equals:'等于',prefix:'开头是'}
export const kinds={task:'普通角色',condition:'条件判断',supervisor:'智能主管',revision:'自动评审',merge:'本地合并 · 不调用模型'}
export function revisionTargets(steps:Step[],node:Step){
  const result:Step[]=[]
  while(node.inputs.length===1){
    const parent=steps.find(n=>n.id===node.inputs[0])
    if(!parent||result.includes(parent)||(parent.control?.kind??'task')!=='task'||steps.filter(n=>n.inputs.includes(parent.id)).length!==1)break
    result.push(parent);node=parent
  }
  return result
}
export function ControlFields({steps,roles,node,change,smart}:{steps:Step[];roles:Role[];node:Step;change:(n:Step)=>void;smart:boolean}){
  const c=node.control??{kind:'task'}
  const outputs=steps.filter(s=>s.inputs.includes(node.id)), targets=revisionTargets(steps,node)
  const name=(s:Step)=>`#${steps.indexOf(s)+1} ${s.control?.kind==='condition'?'条件判断':roles.find(r=>r.id===s.role)?.name??'角色已删除'}`
  const options=(items:Step[])=>[<option key="" value="">请选择节点</option>,...items.map(s=><option key={s.id} value={s.id}>{name(s)}</option>)]
  function update(control:Control){change({...node,control,review:control.kind==='condition'||control.kind==='merge'?false:node.review})}
  function choose(kind:Control['kind']){
    if(kind==='condition')update({kind,op:'contains',value:'',yes:outputs[0]?.id??'',no:outputs[1]?.id??''})
    else if(kind==='revision')update({kind,target:targets[0]?.id??'',limit:2})
    else update({kind})
  }
  return <>
    <label>节点类型<select value={c.kind} onChange={e=>choose(e.target.value as Control['kind'])}>{Object.entries(kinds).map(([id,text])=><option value={id} key={id}>{text}</option>)}</select></label>
    {c.kind==='merge'&&<>
      <p>仅用于最终答复。按连线顺序展示各路已交付原文，不总结、不改写、不额外调用模型。需要分析或消除矛盾时请选择普通角色。</p>
      {(!node.inputs.length||outputs.length>0)&&<p className="route-warning">请连接至少一个上游，并移除本节点的所有出口。</p>}
    </>}
    {c.kind!=='condition'&&c.kind!=='merge'&&<div className="context-options">
      <strong>上下文来源{smart?' · 无损去重':' · 限额去重'}</strong>
      <label><input type="checkbox" disabled={!node.inputs.length||smart} checked={smart||!node.inputs.length||!!node.include_question} onChange={e=>change({...node,include_question:e.target.checked})}/>附上完整用户消息{smart?' · 无损模式始终包含':!node.inputs.length&&' · 入口节点自动包含'}</label>
      {!!node.inputs.length&&<label><input type="checkbox" checked={!!node.include_ancestors} onChange={e=>change({...node,include_ancestors:e.target.checked})}/>追溯全部已交付上游（含间接节点）</label>}
      <label><input type="checkbox" checked={!node.inputs.length?!node.exclude_history:!!node.include_history} onChange={e=>change(node.inputs.length?{...node,include_history:e.target.checked}:{...node,include_history:false,exclude_history:!e.target.checked})}/>附上历史对话{!node.inputs.length&&' · 默认包含，可关闭'}</label>
      <label><input type="checkbox" checked={!node.inputs.length?!node.exclude_attachments:!!node.include_attachments} onChange={e=>change(node.inputs.length?{...node,include_attachments:e.target.checked}:{...node,include_attachments:false,exclude_attachments:!e.target.checked})}/>{node.inputs.length?'重新发送原始附件':'接收本轮原始附件'}{!node.inputs.length&&' · 默认包含，可关闭'}</label>
      <small>{smart?'不截断所选内容。超过 12 万字符会停止该节点，不会自动换策略。':'超出预算会缩短历史、上游和附件，执行详情会标明。'}默认只传直接上游。追溯会扩大接收范围，跳过的分支不会传递。</small>
    </div>}
    {c.kind==='condition'&&<>
      <p>本地判断，不调用模型。{node.inputs.length?'合并直接上游的有效输出':'使用本轮用户消息'}，忽略大小写。</p>
      <div className="role-pair rules"><label>规则<select value={c.op} onChange={e=>update({...c,op:e.target.value as keyof typeof operations})}>{Object.entries(operations).map(([id,text])=><option key={id} value={id}>{text}</option>)}</select></label>
      <label>匹配文本<input placeholder="例如：报错" maxLength={500} value={c.value} onChange={e=>update({...c,value:e.target.value})}/></label></div>
      <div className="role-pair routes">{(['yes','no'] as const).map(k=>{
        const other=k==='yes'?'no':'yes'
        return <label key={k}>{k==='yes'?'满足时':'不满足时'}<select value={outputs.some(s=>s.id===c[k])?c[k]:''} onChange={e=>update({...c,[k]:e.target.value,[other]:c[other]===e.target.value?c[k]:c[other]})}>{options(outputs)}</select></label>
      })}</div>
      {(outputs.length!==2||outputs.some(s=>s.inputs.length!==1))&&<p className="route-warning">请先连接两个独立出口，再回来指定去向。需要汇合时，请在出口之后连接。</p>}
    </>}
    {c.kind==='supervisor'&&<>
      <p>由此角色按任务和候选职责选择一个或多个角色。选中角色可并行工作，未选分支自动跳过。</p>
      <p className="candidates">候选：{outputs.map(name).join('、')||'还未连接'}</p>
      {(outputs.length<2||outputs.some(s=>s.inputs.length!==1))&&<p className="route-warning">主管至少需要两个直接候选，候选不能同时接收其他上游。</p>}
    </>}
    {c.kind==='revision'&&<>
      <div className="role-pair"><label>未通过时退回<select value={targets.some(t=>t.id===c.target)?c.target:''} onChange={e=>update({...c,target:e.target.value})}>{options(targets)}</select></label>
      <label>打回上限<select value={c.limit} onChange={e=>update({...c,limit:Number(e.target.value)})}>{[1,2,3,4,5].map(v=><option key={v} value={v}>{v} 次</option>)}</select></label></div>
      {!targets.length&&<p className="route-warning">请从普通角色单线连接到评审，路径不能分叉。不需要画反向连线。</p>}
      <p>未通过时，作者会收到上一版和修改意见。沿途角色和评审将重新执行，达到上限仍未通过则停止，不向下游交付。</p>
    </>}
  </>
}
