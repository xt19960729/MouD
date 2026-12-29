// Run with Node 24. No installed agent, desktop history or external service is used.
import test from 'node:test'
import assert from 'node:assert/strict'
import {createElement} from 'react'
import {renderToStaticMarkup} from 'react-dom/server'
import {createServer} from 'vite'

const progress={started:100,elapsed:3200,tokens:42,context:4096,
  events:[{id:'a',kind:'tool',state:'running',title:'读取文件',detail:'main.rs'}],
  plan:[{step:'检查目录',status:'inProgress'}]}
const pending={role:'assistant',text:'',pending:true,progress,nodes:[]}

test('workflow cost view sums retries, excludes reused jobs and distinguishes omitted content from savings',async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {RunTrace}=await vite.ssrLoadModule('/RunTrace.tsx')
    const stages=['a','b','end'].map((id,i)=>({id,inputs:i===2?['a','b']:[],role:{name:id,selection:{},agent:'codex'}}))
    const call={mode:'smart',chars:123,saved:32,history:1,sources:[1,2],shortened:[],tokens:50}
    const nodes=stages.map((_,i)=>({status:i===2?'running':'done',reused:i===1,started:0,text:'answer',
      deliveries:i===2?[{...call,mode:'balanced',tokens:null,shortened:['上游 2']}]:i===1?[{...call,tokens:99999}]:[call,call]}))
    const render=()=>renderToStaticMarkup(createElement(RunTrace,{flow:{stages,name:'示例'},reply:{...pending,nodes},message:1,id:'a',busy:true}))
    const html=render()
    for(const str of ['3 次执行','输入 369 字符','去重减少 96 字符','实报 100 tokens','2/3 次','1 次有省略','上游 2','实际来源：#1、#2'])assert.ok(html.includes(str),str)
    assert.doesNotMatch(html,/99999|99,999/)
    stages[2].control={kind:'merge'}
    nodes[2].deliveries=[]
    assert.match(render(),/本地合并 · 不调用模型/)
  } finally {await vite.close()}
})

test('reply patches only the current turn; stopped and stale updates are ignored',async()=>{
  const events=new Map()
  const state={runs:{active:{status:'active'},other:{status:'other'}},chats:[{id:'active',messages:[pending]},{id:'other',messages:[pending]}]}
  globalThis.window={__TAURI__:{
    event:{async listen(name,fn){events.set(name,fn);return ()=>events.delete(name)}},
    core:{async invoke(name,{action}){
      assert.equal(action.type,'state');assert.equal(events.size,2)
      events.get('state')({payload:state})
    }}
  }}
  try {
    await import('../src/renderer/bridge.ts')
    const updates=[]
    const off=window.tide.subscribe(s=>updates.push(s))
    await new Promise(resolve=>setImmediate(resolve))
    function send(id,started,text){events.get('reply')({payload:[id,0,{...pending,text,progress:{...progress,started}},'正在回复…']})}
    send('missing',100,'wrong');send('active',99,'old');send('active',100,'第一段')
    assert.equal(updates.length,2)
    assert.equal(updates[1].chats[0].messages[0].text,'第一段')
    assert.equal(updates[0].chats[0].messages[0].text,'')
    assert.equal(updates[1].chats[1],state.chats[1])
    send('other',100,'并行输出')
    assert.equal(updates[2].chats[1].messages[0].text,'并行输出')
    assert.equal(updates[2].chats[0].messages[0].text,'第一段')
    assert.equal(updates[1].runs.other.status,'other')
    events.get('state')({payload:{...updates[2],runs:{other:updates[2].runs.other}}})
    send('active',100,'late');assert.equal(updates.length,4)
    send('other',100,'继续');assert.equal(updates[4].chats[1].messages[0].text,'继续')
    off();await new Promise(resolve=>setImmediate(resolve));assert.equal(events.size,0)
  } finally {delete globalThis.window}
})

test('refreshing the model picker keeps existing choices and shows the model source afterwards', async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {ModelPicker}=await vite.ssrLoadModule('/ModelPicker.tsx')
    const render=refreshing=>renderToStaticMarkup(createElement(ModelPicker,{
      agent:'dsh',panel:'model',locked:false,choice:{model:null,effort:null},
      catalog:{current:'workbuddy/local',models:[{id:'workbuddy/local',efforts:[]}],notice:'本机配置',refreshing}
    }))
    const loading=render(true)
    assert.match(loading,/正在刷新/)
    assert.match(loading,/title="workbuddy\/local"/)
    assert.match(loading,/title="刷新模型列表" disabled/)
    const ready=render(false)
    assert.match(ready,/本机配置/)
    assert.doesNotMatch(ready,/正在刷新|title="刷新模型列表" disabled/)
  } finally {await vite.close()}
})

test('live timeline renders real activity, stops animating and collapses on success',async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {Timeline}=await vite.ssrLoadModule('/Timeline.tsx')
    const render=m=>renderToStaticMarkup(createElement(Timeline,{m,status:'正在执行…'}))
    const live=render(pending)
    for(const part of ['正在执行…','读取文件','main.rs','检查目录','42 tokens','aria-expanded="true"'])assert.ok(live.includes(part),part)
    const finished={...pending,pending:false,progress:{...progress,events:[{...progress.events[0],state:'stopped'}]}}
    assert.match(render(finished),/aria-expanded="false"/)
    const stopped=render({...finished,error:'已停止生成。'})
    assert.match(stopped,/中断/);assert.doesNotMatch(stopped,/\bspin\b/)
    assert.equal(render({...finished,progress:{started:0,events:[],plan:[]}}),'')
  } finally {await vite.close()}
})

test('workflow trace shows gates, dependencies and elapsed time without treating a pause as a failure',async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {RunTrace,needsReview,affectedNodes}=await vite.ssrLoadModule('/RunTrace.tsx')
    const stages=['end','left','right','draft'].map((id,i)=>({id,inputs:[['draft','right'],[],[],['left']][i],role:{name:id,selection:{},agent:'codex'},review:i===1}))
    const flow={name:'审阅流程',stages}
    assert.deepEqual([...affectedNodes(flow,'left')],['left','draft','end'])
    const nodes=['waiting','review','done','waiting'].map((status,i)=>({status,started:100,elapsed:2400,reused:i===2,text:i===1?'节点初稿':'',input_chars:2048}))
    const reply={...pending,nodes,pending:false}
    const render=r=>renderToStaticMarkup(createElement(RunTrace,{flow,reply:r,message:1,id:'a'}))
    const html=render(reply)
    const streaming=render({...reply,pending:true,nodes:nodes.map((n,i)=>i===3?{...n,status:'running',text:'正在逐段回复'}:n)})
    assert.match(streaming,/class="run-output" aria-busy="true">正在逐段回复/)
    assert.ok(needsReview(reply));assert.equal(needsReview({...reply,pending:true}),false)
    for(const str of ['待确认','修改结果','确认并继续','结束本轮','节点初稿','已复用','2.4 秒','执行图','提示词文本约 2,048 字符'])assert.ok(html.includes(str),str)
    assert.doesNotMatch(render({...reply,pending:true}),/确认并继续/)
    assert.doesNotMatch(render({...reply,error:'中断'}),/确认并继续/)
    assert.match(render({...reply,nodes:nodes.map(n=>({...n,status:'done'}))}),/aria-expanded="false"/)
  }finally{await vite.close()}
})

test('trace distinguishes skipped routes and shows earlier drafts and dispatch decisions',async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try{
    const {RunTrace}=await vite.ssrLoadModule('/RunTrace.tsx')
    const {revisionTargets}=await vite.ssrLoadModule('/ControlFields.tsx')
    const stages=['主管','写手','候补','编辑'].map((id,i)=>({id,role:{name:id,agent:'codex',selection:{}},inputs:[[],['主管'],['主管'],['写手','候补']][i]}))
    stages[0].control={kind:'supervisor'}
    const nodes=['review','waiting','skipped','waiting'].map(status=>({status,text:''}))
    Object.assign(nodes[0],{selected:['写手'],decision:'主管已分派'})
    const render=()=>renderToStaticMarkup(createElement(RunTrace,{flow:{stages,name:'example'},reply:{...pending,pending:false,nodes}}))
    assert.match(render(),/主管已分派 → #2 写手/);assert.match(render(),/已跳过/)
    stages[3].inputs=['写手'];stages[3].control={kind:'revision',target:'写手',limit:2}
    assert.deepEqual(revisionTargets(stages,stages[3]).map(s=>s.id),['写手'])
    stages[2].inputs=['写手'];assert.deepEqual(revisionTargets(stages,stages[3]),[])
    nodes[0].status='done';nodes[3].status='review';nodes[3].attempts=[{text:'初稿',feedback:'补充结论'}]
    for(const text of ['初稿','补充结论','第 1 次打回','1/2 次'])assert.ok(render().includes(text),text)
  }finally{await vite.close()}
})

test('sent text has a copy action alongside attachments and project access stays visible', async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {UserMessage,AccessPicker}=await vite.ssrLoadModule('/ChatActions.tsx')
    const files=[{id:'1',name:'note.txt',mime:'text/plain',size:9}]
    const sent=text=>renderToStaticMarkup(createElement(UserMessage,{message:{text,files}}))
    const markup=sent('第一行\n  第二行')
    assert.match(markup,/aria-label="复制我的消息"/)
    assert.ok(markup.includes('第一行\n  第二行'))
    assert.ok(markup.includes('note.txt'))
    assert.doesNotMatch(sent(''),/复制我的消息/)
    const picker=(access,locked=false,restricted=true)=>renderToStaticMarkup(createElement(AccessPicker,{
      cwd:'D:/example',access,locked,restricted,restrictedCodex:restricted,open:true
    }))
    const readonly=picker('read-only')
    assert.match(readonly,/工作区权限：只读/)
    assert.ok(readonly.includes('D:/example') && readonly.includes('工作区读写') && readonly.includes('Windows'))
    assert.match(picker('workspace-write'),/工作区权限：受限读写/)
    assert.match(picker('workspace-write',false,false),/工作区权限：工作区读写/)
    assert.match(readonly,/disabled="" aria-pressed="false"/)
    assert.doesNotMatch(picker('read-only',false,false),/disabled/)
    assert.match(picker('read-only',true),/disabled/)
    assert.doesNotMatch(picker('read-only',true),/access-menu/)
  } finally {await vite.close()}
})

test('runtime controls reflect the selected source, missing installs and agent locks',async()=>{
  const vite=await createServer({server:{middlewareMode:true,hmr:false,watch:null},optimizeDeps:{noDiscovery:true}})
  try {
    const {RuntimePicker,RuntimeSettings}=await vite.ssrLoadModule('/RuntimePicker.tsx')
    const tool={id:'codex',path:'desktop.exe',cli:null,chat:'desktop.exe'}
    const props={tool,mode:'auto',open:true,locked:false,pinned:false}
    const picker=renderToStaticMarkup(createElement(RuntimePicker,props))
    assert.match(picker,/class="runtime-options"/)
    assert.match(picker,/disabled=""[^>]*><span>CLI/)
    assert.match(picker,/aria-pressed="true"/)
    for(const lock of [{locked:true},{pinned:true,open:false}]){
      const html=renderToStaticMarkup(createElement(RuntimePicker,{...props,...lock}))
      assert.match(html,/disabled=""/)
      assert.doesNotMatch(html,/runtime-options/)
    }
    const settings=renderToStaticMarkup(createElement(RuntimeSettings,{...props,mode:'cli',tool:{...tool,path:null}}))
    assert.match(settings,/details open=""/)
    assert.match(settings,/desktop.exe/)
    assert.match(settings,/disabled="" aria-pressed="true"/)
  } finally { await vite.close() }
})
