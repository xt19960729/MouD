import { useLayoutEffect, useRef, useState, type CSSProperties, type MouseEvent } from 'react'
import { ChevronDown, ChevronRight, Ellipsis, Folder, FolderOpen, FolderPlus, FolderMinus, PanelsTopLeft, PencilLine, Pin, PinOff, SquarePen, Trash2, Workflow } from 'lucide-react'
import type { Action, Chat, Project, State } from '../shared/model'
import { needsReview } from './RunTrace'

export function when(ts: number) {
  const today = new Date().setHours(0,0,0,0)
  if (ts >= today) return new Date(ts).toTimeString().slice(0,5)
  if (ts >= today - 86400000) return '昨天'
  return new Date(ts).toLocaleDateString('zh-CN', {month:'numeric', day:'numeric'})
}

export type SidebarMenu = { kind:'chat'|'project'; id:string; position:CSSProperties }
type Props = {
  state:State; studio:boolean; act:(action:Action)=>Promise<boolean>
  open:(id:string)=>void; edit:(chat:Chat,action:'rename'|'delete')=>void
  selectProject:(path:string)=>void; removeProject:(project:Project)=>void
  menu?:SidebarMenu; setMenu:(menu?:SidebarMenu)=>void
}
const recentLimit = 5

export function ProjectList({state,studio,act,open,edit,selectProject,removeProject,menu,setMenu}:Props) {
  const {projects,chats,active,cwd,runs={}} = state
  const current = cwd.toLocaleLowerCase()
  const [folded,fold] = useState<Record<string,boolean>>({})
  const [all,showAll] = useState<Record<string,boolean>>({})
  const list = useRef<HTMLDivElement>(null)
  const groups = new Map<string,Chat[]>()
  for(const chat of chats){
    const key=chat.cwd.toLocaleLowerCase()
    const group=groups.get(key)
    if(group)group.push(chat)
    else groups.set(key,[chat])
  }
  const entries = projects.map(project=>({project,key:project.path.toLocaleLowerCase()}))
    .sort((a,b)=>Number(b.key===current)-Number(a.key===current))
  function toggleMenu(e:MouseEvent,kind:SidebarMenu['kind'],id:string){
    e.preventDefault()
    e.stopPropagation()
    const rect=e.currentTarget.getBoundingClientRect()
    const vertical=rect.bottom>window.innerHeight/2?{bottom:window.innerHeight-rect.top+3}:{top:rect.bottom+3}
    setMenu(menu?.kind===kind&&menu.id===id?undefined:{kind,id,position:{right:window.innerWidth-rect.right,...vertical}})
  }

  // A search result or a new chat can select an item inside a folded group.
  useLayoutEffect(()=>{
    fold(prev=>{
      if(!(current in prev)) return prev
      const next={...prev}
      delete next[current]
      return next
    })
    if(list.current) list.current.scrollTop=0
  },[current,active])
  useLayoutEffect(()=>{
    list.current?.querySelector('.current')?.scrollIntoView({block:'nearest'})
  },[active,current,studio,folded[current],all[current]])
  useLayoutEffect(()=>{
    if(!menu)return
    const close=()=>setMenu()
    window.addEventListener('resize',close)
    return ()=>window.removeEventListener('resize',close)
  },[menu,setMenu])

  return <div className="project-list">
    <h3>项目<button title="添加项目文件夹" aria-label="添加项目文件夹" onClick={()=>act({type:'pick'})}><FolderPlus/></button></h3>
    <div ref={list} className="project-scroll" onScroll={()=>{if(menu)setMenu()}}>
      {!entries.length && <div className="project-empty">添加文件夹后，这里会按项目整理对话。</div>}
      {entries.map(({project,key})=>{
        const selected=key===current
        const collapsed=folded[key]??!selected
        const items=groups.get(key)??[]
        const reviewing=(chat:Chat)=>needsReview(chat.messages.at(-1))
        const pins=collapsed?[]:items.filter(chat=>chat.pinned)
        const others=collapsed?[]:items.filter(chat=>!chat.pinned)
        const recent=others.filter((chat,i)=>i<recentLimit||chat.id===active||runs[chat.id]||reviewing(chat))
        const hidden=others.length-recent.length
        const projectMenu=menu?.kind==='project'&&menu.id===key
        const choose=()=>{
          if(selected&&collapsed)fold(prev=>({...prev,[key]:false}))
          selectProject(project.path)
        }
        return <section className={'project-group'+(selected?' selected':'')} key={key}>
          <div className="project-head" onContextMenu={e=>toggleMenu(e,'project',key)}>
            <button className="project-open" title={project.path} onClick={choose}>
              {selected?<FolderOpen/>:<Folder/>}<span>{project.name}</span>
              {collapsed&&items.some(c=>runs[c.id])&&<i className="pulse" title="运行中"/>}
              {collapsed&&items.some(reviewing)&&<small className="gate-badge">待确认</small>}
            </button>
            <button className="project-more" title="项目选项" aria-label={'项目选项：'+project.name} aria-expanded={projectMenu}
              onClick={e=>toggleMenu(e,'project',key)}><small>{items.length}</small><Ellipsis/></button>
            <button className="project-collapse" aria-label={collapsed?'展开项目':'折叠项目'} aria-expanded={!collapsed}
              onClick={()=>fold(prev=>({...prev,[key]:!collapsed}))}><ChevronRight/></button>
            {projectMenu && <div className="options pop" style={menu.position}>
              <button onClick={choose}><SquarePen/>新建对话</button>
              <button className="remove-project" onClick={()=>removeProject(project)}><FolderMinus/>移除项目</button>
            </div>}
          </div>
          {!collapsed && <div className="project-chats">
            {!items.length && <div className="project-no-chats">暂无对话</div>}
            {[...pins,...(all[key]?others:recent)].map(chat=>{
              const chosen=!studio&&chat.id===active
              return <div key={chat.id} className={'row'+(chosen?' current':'')}>
                <button className="chat" aria-current={chosen?'page':undefined} title={chat.title+' · '+when(chat.updated)+' · '+chat.cwd} onClick={()=>open(chat.id)}>
                  {chat.pinned&&<Pin className="pin-mark" aria-label="已置顶"/>}
                  {runs[chat.id]?<i className="pulse" title="运行中"/>:!chat.pinned&&chat.workflow&&<Workflow/>}
                  <span>{chat.title}</span>{reviewing(chat)?<time className="gate-badge">待确认</time>:<time>{when(chat.updated)}</time>}
                </button>
                <button className="more" aria-label="对话选项" aria-expanded={menu?.kind==='chat'&&menu.id===chat.id}
                  onClick={e=>toggleMenu(e,'chat',chat.id)}><Ellipsis/></button>
                {menu?.kind==='chat'&&menu.id===chat.id && <div className="options pop" style={menu.position}>
                  <button onClick={()=>act({type:'popout',id:chat.id})}><PanelsTopLeft/>独立窗口打开</button>
                  <button onClick={()=>act({type:'pin',id:chat.id,pinned:!chat.pinned})}>{chat.pinned?<><PinOff/>取消置顶</>:<><Pin/>置顶对话</>}</button>
                  <button onClick={()=>edit(chat,'rename')}><PencilLine/>重命名</button>
                  <button onClick={()=>edit(chat,'delete')} disabled={!!runs[chat.id]}><Trash2/>删除对话</button>
                </div>}
              </div>
            })}
            {hidden>0&&<button className="project-history" aria-expanded={!!all[key]} onClick={()=>showAll(prev=>({...prev,[key]:!prev[key]}))}>
              <ChevronDown/>{all[key]?'收起历史对话':'再显示 '+hidden+' 条对话'}
            </button>}
          </div>}
        </section>
      })}
    </div>
  </div>
}
