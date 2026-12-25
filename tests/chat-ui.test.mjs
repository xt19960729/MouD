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

test('reply patches only the current turn; stopped and stale updates are ignored',async()=>{
  const events=new Map()
  const state={running:'active',chats:[{id:'active',messages:[pending]},{id:'other',messages:[]}]}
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
    send('other',100,'wrong');send('active',99,'old');send('active',100,'第一段')
    assert.equal(updates.length,2)
    assert.equal(updates[1].chats[0].messages[0].text,'第一段')
    assert.equal(updates[0].chats[0].messages[0].text,'')
    assert.equal(updates[1].chats[1],state.chats[1])
    events.get('state')({payload:{...updates[1],running:null}})
    send('active',100,'late');assert.equal(updates.length,3)
    off();await new Promise(resolve=>setImmediate(resolve));assert.equal(events.size,0)
  } finally {delete globalThis.window}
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
