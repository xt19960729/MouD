import {names,localStep,type Chat,type Agent} from '../shared/model'

export type Dimension='project'|'model'|'role'
type Row={name:string; tokens:number; calls:number; missing:number}
export function usage(chats:Chat[],dimension:Dimension,since:number,project?:string){
  const rows=new Map<string,Row>()
  for(const c of chats){
    if(project&&c.cwd.toLowerCase()!==project.toLowerCase())continue
    function add(time:number,agent:Agent,model:string|null|undefined,role:string,count?:number|null){
      if(time<since)return
      const name=dimension==='project'?c.cwd:dimension==='role'?role:names[agent]+' · '+(model||'默认 / 未记录')
      const key=dimension==='project'?name.toLowerCase():name
      const row=rows.get(key)??{name,tokens:0,calls:0,missing:0}
      row.calls++
      if(count!=null)row.tokens+=count
      else row.missing++
      rows.set(key,row)
    }
    for(const m of c.messages){
      if(m.role!=='assistant'||m.progress.copied)continue
      const p=m.progress
      if(!c.workflow){
        if(!m.pending)add(p.started,m.agent??c.agent,p.model,'普通对话',p.usage)
        continue
      }
      m.nodes.forEach((n,i)=>{
        const stage=c.workflow?.stages[i]
        if(!stage||localStep(stage)||n.reused)return
        const calls=n.deliveries??[]
        calls.forEach((d,j)=>{
          if(n.status==='running'&&j===calls.length-1)return
          add(d.started||p.started,stage.role.agent,stage.role.selection.model,stage.role.name,d.tokens)
        })
        if(!calls.length&&n.started&&n.status!=='running')add(n.started,stage.role.agent,stage.role.selection.model,stage.role.name)
      })
    }
  }
  return Array.from(rows.values()).sort((a,b)=>b.tokens-a.tokens||b.calls-a.calls)
}

// Trim shared edges before a bounded line LCS. Large rewrites fall back
// to a single replacement block without allocating a quadratic matrix.
export function lineDiff(before:string|null,after:string|null){
  const lines=(s:string|null)=>s?s.split('\n'):[]
  const a=lines(before),b=lines(after)
  let start=0,end=0
  while(start<a.length&&start<b.length&&a[start]===b[start])start++
  while(end<a.length-start&&end<b.length-start&&a[a.length-end-1]===b[b.length-end-1])end++
  const n=a.length-start-end,m=b.length-start-end,stride=m+1
  const table=(n+1)*stride<=1200000?new Uint32Array((n+1)*stride):null
  if(table){
    for(let i=n-1;i>=0;i--)for(let j=m-1;j>=0;j--){
      const k=i*stride+j
      table[k]=a[start+i]===b[start+j]?1+table[k+stride+1]:Math.max(table[k+1],table[k+stride])
    }
  }
  const result:{kind:string;text:string}[]=[]
  let left=0,right=0,size=0,clipped=false
  function put(kind:string,line:string){
    if(result.length>=1800||size>110000){clipped=true;return}
    if(kind!=='+')left++
    if(kind!=='-')right++
    const fmt=(n:number)=>String(n||'').padStart(5,' ')
    const body=line.replace(/\r$/,'␍')
    const text=fmt(kind==='+'?0:left)+' '+fmt(kind==='-'?0:right)+'  '+kind+' '+body.slice(0,4000)+(body.length>4000?' …':'')+'\n'
    if(body.length>4000)clipped=true
    size+=text.length
    result.push({kind,text})
  }
  left=right=Math.max(0,start-4)
  for(let x=left;x<start;x++)put(' ',a[x])
  let i=0,j=0
  while((i<n||j<m)&&result.length<=1800&&size<=110000){
    if(result.length===1800){clipped=true;break}
    if(i<n&&j<m&&a[start+i]===b[start+j]){put(' ',a[start+i++]);j++}
    else if(i<n&&(j===m||!table||table[(i+1)*stride+j]>=table[i*stride+j+1]))put('-',a[start+i++])
    else put('+',b[start+j++])
  }
  if(i<n||j<m)clipped=true
  for(let x=0;x<Math.min(4,end);x++)put(' ',a[a.length-end+x])
  return {result,clipped}
}
