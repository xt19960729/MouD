// Run tests/attachment-preview.mjs and open #workspace; #files and #search are visual fixtures.
export async function workspace({state,update,wait,expect,last,report}){
  const $=selector=>document.querySelector(selector)
  const all=selector=>Array.from(document.querySelectorAll(selector))
  const key=key=>window.dispatchEvent(new KeyboardEvent('keydown',{key,ctrlKey:true}))
  function type(selector,value){
    const field=$(selector)
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field),'value').set.call(field,value)
    field.dispatchEvent(new Event('input',{bubbles:true}))
  }
  const message=(text,i)=>({role:i%2?'assistant':'user',text,files:[],nodes:[],progress:{started:0,events:[],plan:[]}})
  const chats=Array.from({length:8},(_,i)=>({
    id:String(i),cwd:state.cwd,title:i===7?'长期需求整理':'版本规划 '+i,agent:'codex',updated:Date.now()-i*3600000,
    messages:[],selection:{}
  }))
  chats[0].messages=Array.from({length:30},(_,i)=>message(i===2?'请核对这个版本的交付时间。':'普通消息 '+i,i))
  chats[1].cwd='D:/demo'
  chats[1].messages=[message('另一个项目的交付时间',0)]
  const flow={id:'f',name:'团队',stages:['设计','验收'].map((name,index)=>({id:String(index),inputs:index?['0']:[],role:{name,agent:'codex',selection:{},duty:'检查'}}))}
  const nodes=['第一阶段的验收清单','最终答复'].map(text=>({text,status:'done',deliveries:[],decision:'',attempts:[]}))
  chats[2].workflow=flow
  chats[2].messages=[message('检查',0),{...message('最终答复',1),nodes}]
  const sample={...state,projects:[state.projects[0],{name:'demo',path:'D:/demo',access:'read-only'}],chats,active:'0'}
  update(sample)
  await wait(()=>$('.project-history')&&$('.current'))
  $('.project-history').click()
  await wait(()=>all('.row').length===7)
  all('.row .more').at(-1).click()
  await wait(()=>$('.lucide-pin'))
  $('.options .lucide-pin').parentElement.click()
  await wait(()=>last()?.type==='pin')
  expect(last().id==='7'&&last().pinned,'wrong chat pinned')
  chats[7].pinned=true
  update({...sample,chats:[...chats]})
  await wait(()=>$('.row:first-child .pin-mark'))
  $('.project-history').click()
  await wait(()=>all('.row').length===6)
  type('.composer textarea','请检查：原内容，保留后文')
  await wait(()=>!$('.send').disabled)
  $('.composer textarea').setSelectionRange(4,7)
  key('p')
  await wait(()=>all('.file-entries button').length===2)
  expect(document.activeElement===$('.file-index input'),'file filter not focused')
  const order=$('.file-index select')
  order.value='time';order.dispatchEvent(new Event('change',{bubbles:true}))
  await wait(()=>$('.file-entries button').title==='说明.md')
  $('.file-entries button[title="设计文档"]').click()
  await wait(()=>all('.file-entries button').length===3)
  $('.file-entries button[title="缺失文件.txt"]').click()
  await wait(()=>$('.file-body [role=alert]'))
  expect($('.file-actions button').disabled,'invalid path usable')
  $('.file-entries button[title="示意图.png"]').click()
  await wait(()=>$('.file-body img')?.naturalWidth>0)
  $('.file-entries button[title="首页 页面.html"]').click()
  await wait(()=>$('.file-body pre'))
  expect(!$('.file-body h1')&&$('.file-body pre').textContent.includes('<h1>'),'active HTML')
  if(location.hash==='#files')return
  type('.file-index input','HTML')
  await wait(()=>all('.file-entries button').length===1)
  $('.file-entries button').click()
  await wait(()=>$('.file-body pre'))
  $('.file-actions button').click()
  await wait(()=>!$('dialog'))
  expect($('.composer textarea').value==='请检查：@"设计文档/首页 页面.html" ，保留后文','draft changed: '+$('.composer textarea').value)
  expect(last().type==='pin','unexpected model call')
  key('k')
  await wait(()=>$('.chat-search input')&&document.activeElement===$('.chat-search input'))
  type('.chat-search input','交付时间')
  await wait(()=>all('.search-results mark').length===2)
  if(location.hash==='#search')return
  $('.search-scope button:nth-child(2)').click()
  await wait(()=>all('.search-results button').length===1)
  $('.search-results button').click()
  await wait(()=>last().type==='open'&&last().id==='0'&&$('.jump-end'))
  const dest=$('.messages').children[2].getBoundingClientRect(),area=$('.scroll').getBoundingClientRect()
  expect(dest.top>=area.top-1&&dest.top<area.bottom,'jump missed')
  key('k')
  await wait(()=>$('.chat-search input'))
  type('.chat-search input','验收清单')
  await wait(()=>$('.search-results mark'))
  $('.search-results button').click()
  await wait(()=>last().id==='2')
  update({...sample,active:'2'})
  await wait(()=>$('.run-output')?.textContent==='第一阶段的验收清单')
  report('PASS: project files, static preview, draft insertion, pin, search scope, message and workflow jump')
}
