import {useDeferredValue, useMemo, useState} from 'react'
import {Workflow} from 'lucide-react'
import {names, type Chat} from '../shared/model'
import {AgentIcon} from './Art'
import {when} from './ProjectList'

export type Location = {id:string;message:number;node?:number}
type Hit={chat:Chat;label:string;snippet:string;target?:Location}

export function searchChats(chats:Chat[],query:string,project:string,limit:number){
  const hits:Hit[]=[]
  const needle=query.trim().toLowerCase()
  function match(text:string){
    const at=text.toLowerCase().indexOf(needle)
    if(at<0)return
    const start=Math.max(0,at-20), end=at+needle.length+46
    return (start?'…':'')+text.slice(start,end).replace(/\s+/g,' ')+(end<text.length?'…':'')
  }
  for(const chat of chats){
    if(project&&project.toLowerCase()!==chat.cwd.toLowerCase())continue
    const before=hits.length
    if(needle){
      for(let i=chat.messages.length-1;i>=0;i--){
        const m=chat.messages[i]
        const target={id:chat.id,message:i}
        const text=match(m.text)
        if(text)hits.push({chat,label:m.role==='user'?'提问':'答复',snippet:text,target})
        for(const f of m.files??[]){
          const snippet=match(f.name)
          if(snippet)hits.push({chat,label:'附件',snippet,target})
        }
        for(const [node,n] of (m.nodes??[]).entries()){
          if(!n.text||n.text===m.text)continue
          const snippet=match(n.text)
          if(snippet)hits.push({chat,label:chat.workflow?.stages[node]?.role.name||'节点',snippet,target:{...target,node}})
        }
        if(hits.length>=limit)return hits.slice(0,limit)
      }
    }
    if(before===hits.length){
      const meta=[chat.title,chat.cwd,names[chat.agent],chat.workflow?.name??'']
      const snippet=needle?meta.map(match).find(Boolean):chat.cwd
      if(snippet)hits.push({chat,label:'',snippet})
    }
    if(hits.length>=limit)break
  }
  return hits
}

function Highlight({text,query}:{text:string;query:string}){
  const index=query?text.toLowerCase().indexOf(query.toLowerCase()):-1
  if(index<0)return <>{text}</>
  return <>{text.slice(0,index)}<mark>{text.slice(index,index+query.length)}</mark>{text.slice(index+query.length)}</>
}
export function ChatSearch({chats,project,open}:{chats:Chat[];project:string;open:(id:string,location?:Location)=>void}){
  const [text,change]=useState('')
  const [local,scope]=useState(false)
  const [limit,show]=useState(40)
  const query=useDeferredValue(text.trim())
  const hits=useMemo(()=>searchChats(chats,query,local?project:'',limit+1),[chats,query,project,local,limit])
  return <div className="chat-search">
    <input data-initial-focus placeholder="搜索标题、消息、节点结果或附件名" value={text} maxLength={200}
      onChange={e=>{change(e.target.value);show(40)}}
      onKeyDown={e=>{if(e.key==='Enter'&&!e.nativeEvent.isComposing&&text.trim()===query&&hits[0])open(hits[0].chat.id,hits[0].target)}}/>
    <div className="search-scope">
      <button aria-pressed={!local} onClick={()=>scope(false)}>全部项目</button>
      <button aria-pressed={local} title={project} onClick={()=>scope(true)}>当前项目</button>
      <small>Enter 打开第一条</small>
    </div>
    <div className="results search-results" key={query+':'+local}>
      {hits.slice(0,limit).map(({chat,label,snippet,target},i)=><button key={i} title={chat.cwd+' · '+chat.title} onClick={()=>open(chat.id,target)}>
        {chat.workflow?<Workflow/>:<AgentIcon agent={chat.agent}/>}
        <span><strong><Highlight text={chat.title} query={query}/></strong>
          <span>{label&&label+' · '}<Highlight text={snippet} query={query}/></span></span>
        <small>{chat.cwd.split(/[\\/]/).at(-1)}<br/>{when(chat.updated)}</small>
      </button>)}
      {!hits.length&&<p>没有找到对话</p>}
      {hits.length>limit&&<button className="show-more" onClick={()=>show(limit+40)}>显示更多结果</button>}
    </div>
  </div>
}
