// Production UI with a simulated running conversation. No disk writes or agents.
export async function activity({state,update,wait,expect,last,report}){
  const $=s=>document.querySelector(s)
  const button=label=>[...document.querySelectorAll('button')].find(b=>b.textContent===label)
  const type=(s,text)=>{
    const field=$(s)
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field),'value').set.call(field,text)
    field.dispatchEvent(new Event('input',{bubbles:true}))
  }
  const progress={started:Date.now(),elapsed:100,events:[],plan:[],usage:980,model:'mock'}
  const chat={id:'fixture',cwd:state.cwd,updated:Date.now(),agent:'codex',selection:{},title:'检查变更',messages:[
    {role:'user',text:'请修改示例文件',nodes:[],files:[],progress},
    {role:'assistant',text:'正在检查文件',nodes:[],files:[],progress,pending:true}
  ]}
  const sample={...state,chats:[chat],active:chat.id,projects:[{...state.projects[0],access:'workspace-write'}],runs:{fixture:{status:'正在生成…'}}}
  update(sample)
  await wait(()=>$('.enqueue-line button'))
  type('.composer textarea','继续验证')
  await wait(()=>!$('.enqueue-line button').disabled)
  $('.composer textarea').dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true}))
  await wait(()=>last()?.type==='send')
  expect(last().queue&&last().text==='继续验证'&&last().id==='fixture','missing queued message')
  chat.queue=[{key:'one',files:[],text:'继续验证'}]
  update({...sample,chats:[{...chat}]})
  await wait(()=>$('.pending-list'))
  $('.pending-list [title="移除排队消息"]').click()
  await wait(()=>last().type==='queue'&&last().op==='remove')
  const reviews=[{key:'snapshot',time:Date.now(),message:1,size:100,changes:[{kind:'modified',path:'src/styles.css'},{kind:'added',path:'tests/检查.js'}]}]
  const done={...chat,reviews,queue:[],messages:[chat.messages[0],{...chat.messages[1],pending:false,text:'已更新样式。'}]}
  update({...sample,chats:[done],runs:{}})
  await wait(()=>$('.review-link'))
  $('.review-link').click()
  await wait(()=>$('.code-diff .gain'))
  expect($('.code-diff .loss').textContent.includes('red'),'diff missing')
  expect($('dialog').scrollWidth<=$('dialog').clientWidth,'dialog overflow')
  $('footer .danger').click()
  await wait(()=>$('.restore-confirm'))
  expect(last().type!=='rollback','unconfirmed rollback')
  $('.restore-confirm .danger').click()
  await wait(()=>last().type==='rollback')
  expect(last().key==='snapshot'&&last().index===null,'wrong rollback')
  button('Token 用量').click()
  await wait(()=>$('.usage-total')?.textContent.includes('980'))
  button('按模型').click()
  await wait(()=>$('.usage-rows')?.textContent.includes('mock'))
  button('项目记忆').click()
  await wait(()=>$('.activity-panel textarea'))
  type('.activity-panel textarea','使用中文回复')
  button('保存记忆').click()
  await wait(()=>last().type==='memory')
  expect(last().text==='使用中文回复'&&last().path===state.cwd,'memory scope')
  button('变更与回滚').click()
  await wait(()=>$('.code-diff'))
  $('dialog').style.marginTop='75px'
  report('PASS: queue, remove, diff, confirm rollback, token usage, project memory')
}
