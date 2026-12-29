// Run `npm run ui` and `node tests/attachment-preview.mjs`, then open the printed loopback URL.
// Append #sidebar for navigation checks, #preview or #picker for visual review.
// Exercises the production UI against a fake Tauri bridge, with generated files only.
import {readFileSync,readdirSync} from 'node:fs'
import {createServer} from 'node:http'
import {zipSync,strToU8} from 'fflate'
import { sidebar } from './sidebar-preview.mjs'
import { activity } from './activity-preview.mjs'
import { workspace } from './workspace-preview.mjs'
function pdf(){
  const stream='BT /F1 12 Tf 25 65 Td (Tide-PDF) Tj ET'
  const objs=['<< /Type /Catalog /Pages 2 0 R >>','<< /Type /Pages /Count 1 /Kids [3 0 R] >>','<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>','<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',`<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`]
  let doc='%PDF-1.4\n',table='xref\n0 6\n0000000000 65535 f \n'
  objs.forEach((o,i)=>{table+=`${String(doc.length).padStart(10,'0')} 00000 n \n`;doc+=`${i+1} 0 obj\n${o}\nendobj\n`})
  return Buffer.from(doc+table+`trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${doc.length}\n%%EOF`)
}
const samples={
  '设计说明.md':strToU8('第一次测试'),
  '需求.docx':zipSync({'word/document.xml':strToU8('<doc><p><t>项目需求</t></p></doc>')}),
  '方案.pptx':zipSync({'ppt/slides/slide1.xml':strToU8('<sld><p><t>演示文稿</t></p></sld>')}),
  '数据.xlsx':zipSync({'xl/sharedStrings.xml':strToU8('<sst><si><t>名称</t></si></sst>'),'xl/worksheets/sheet1.xml':strToU8('<sheet><row><c r="A1" t="s"><v>0</v></c><c r="B1"><v>22</v></c></row></sheet>')}),
  '参考.pdf':pdf(), '示意图.png':readFileSync('src-tauri/icons/icon.png')
}
function init(fixtures,sidebar,workspace,activity){
  const listeners={},state={active:null,projects:[{name:'Example',path:'D:/Example',access:'read-only'}],cwd:'D:/Example',agent:'codex',modes:{},tools:[{id:'codex',path:'test',cli:'test',chat:'desktop'},{id:'dsh',path:'dsh-desktop',cli:null,chat:'dsh-desktop'}],preferences:{},catalogs:{},library:{flows:[],roles:[]},chats:[]}
  const expect=(value,desc)=>{if(!value)throw Error(desc)}
  const wait=async predicate=>{for(let i=0;i<300;i++){if(predicate())return;await new Promise(r=>setTimeout(r,50))}throw Error(document.querySelector('.toast')?.textContent||'timeout')}
  const status=document.createElement('div');status.style='position:fixed;top:50px;left:10px;color:yellow;background:black;z-index:100;max-width:96%'
  const report=text=>{status.textContent=text;document.title=text;document.body.append(status)}
  let sent,copied,exported,contextChange,lastAction
  Object.defineProperty(navigator,"clipboard",{value:{writeText:async text=>{copied=text}}})
  window.__TAURI__={event:{listen:async(name,fn)=>{listeners[name]=fn;return ()=>{}}},core:{invoke:async(name,{action,text,project,relative})=>{
    if(name==='preview_change')return {before:'body {\n  color: red;\n}',after:'body {\n  color: green;\n}'}
    if(name==='browse_project'){
      expect(project===state.cwd,'wrong workspace')
      const file=(name,folder=false,modified=1000000000000)=>({name,folder,modified,size:357})
      if(!relative)return {kind:'directory',entries:[file('说明.md',false,1700000000000),file('设计文档',true)],limited:false}
      if(relative==='设计文档')return {kind:'directory',entries:[file('示意图.png'),file('首页 页面.html'),file('缺失文件.txt')],limited:false}
      if(relative==='设计文档/示意图.png')return {kind:'image',data:'data:image/png;base64,'+fixtures['示意图.png']}
      if(relative==='设计文档/首页 页面.html')return {kind:'text',data:'<h1>首页预览</h1>',clipped:false}
      throw Error('文件不存在')
    }
    if(name==='export_text'){exported=text;return true}
    lastAction=action
    if(action.type==='mode'){
      const tool=state.tools.find(t=>t.id===action.agent)
      state.modes[tool.id]=action.mode
      tool.path=action.mode==='auto'?tool.cli||tool.chat:tool[action.mode]
      listeners.state({payload:{...state}})
    }
    if(action.type==='access'){
      expect(action.path===state.cwd,'wrong project')
      state.projects[0].access=action.access
      listeners.state({payload:{...state}})
    }
    if(action.type==='state')listeners.state({payload:state})
    if(action.type==='send')sent=action
    if(action.type==='context')contextChange=action
  }}}
  window.addEventListener('load',async()=>{
    try {
      await wait(()=>document.querySelector('.composer textarea'))
      if(location.hash==='#activity'){await activity({state,update:payload=>listeners.state({payload}),wait,expect,last:()=>lastAction,report});return}
      if(['#workspace','#files','#search'].includes(location.hash)){
        await workspace({state,update:payload=>listeners.state({payload}),wait,expect,last:()=>lastAction,report})
        return
      }
      if(['#sidebar','#preview','#picker'].includes(location.hash)){
        await sidebar({state,update:payload=>listeners.state({payload}),wait,expect,last:()=>lastAction,report})
        return
      }
      report('Running test')
      const pickMode = async (index,expected)=>{
        document.querySelector('.runtime .trigger').click()
        await wait(()=>document.querySelector('.runtime-options'))
        document.querySelectorAll('.runtime-options button')[index].click()
        await wait(()=>!document.querySelector('.runtime-options')&&document.querySelector('.runtime .trigger').textContent===expected)
      }
      await pickMode(1,'\u804a\u5929')
      document.querySelector('.settings').click()
      await wait(()=>document.querySelectorAll('.runtime-tabs').length===2)
      const tabs=document.querySelectorAll('.runtime-tabs')
      expect(tabs[0].children[1].getAttribute('aria-pressed')==='true','chat not persisted')
      expect(tabs[1].children[2].disabled&&!tabs[1].children[1].disabled,'desktop only')
      document.querySelector('dialog header button').click()
      await wait(()=>!document.querySelector('dialog'))
      await pickMode(2,'CLI')
      document.querySelector('.access .trigger').click()
      await wait(()=>document.querySelector('.access-menu'))
      document.querySelectorAll('.access-menu button')[1].click()
      await wait(()=>document.querySelector('.access .writable'))
      expect(document.querySelector('.toast')?.textContent.includes('写入检查通过'),'missing workspace validation result')
      await wait(()=>!document.querySelector('.toast'))
      const transfer=new DataTransfer(),paste=new DataTransfer()
      for(const [name,b64] of Object.entries(fixtures)){
        const img=name.endsWith('.png');const file=new File([Uint8Array.from(atob(b64),c=>c.charCodeAt(0))],name,{type:img?'image/png':''});(img?paste:transfer).items.add(file)
      }
      document.querySelector('.composer textarea').dispatchEvent(new ClipboardEvent('paste',{clipboardData:paste,bubbles:true,cancelable:true}))
      await wait(()=>document.querySelector('.file-open img'))
      document.querySelector('main').dispatchEvent(new DragEvent('drop',{dataTransfer:transfer,bubbles:true,cancelable:true}))
      await wait(()=>document.querySelectorAll('.file-card').length===6 || document.querySelector('.toast'))
      expect(!document.querySelector('.toast'),document.querySelector('.toast')?.textContent)
      document.querySelector('.file-open').click();await wait(()=>document.querySelector('.file-preview img')?.naturalWidth>0)
      document.querySelector('.file-preview button').click();await wait(()=>!document.querySelector('.file-preview'))
      document.querySelector('.send').click();await wait(()=>sent)
      expect(sent.source==='cli','wrong runtime sent')
      expect(sent.path===state.cwd&&sent.access==='workspace-write','wrong access sent')
      expect(sent.files.length===6&&sent.files[0].mime==='image/png'&&sent.files[0].data.startsWith('iVBOR'),'PNG missing')
      for(const [i,text] of ['第一次测试','项目需求','演示文稿','B1: 22','Tide-PDF'].entries())expect(sent.files[i+1].data.includes(text),text+' missing')
      await wait(()=>!document.querySelector('.file-card'))
      document.querySelector('.composer textarea').dispatchEvent(new ClipboardEvent('paste',{clipboardData:paste,bubbles:true,cancelable:true}))
      await wait(()=>document.querySelector('.file-open img'))
      document.querySelector('.file-remove').click();await wait(()=>!document.querySelector('.file-card'))
      expect(document.querySelector('.send').disabled,'empty send enabled')
      const preview=new DataTransfer();preview.items.add(paste.files[0]);preview.items.add(transfer.files[0]);preview.items.add(transfer.files[4]);
      document.querySelector('main').dispatchEvent(new DragEvent('drop',{dataTransfer:preview,bubbles:true,cancelable:true}))
      await wait(()=>document.querySelectorAll('.file-card').length===3)
      const original='我的消息\n  多行文本'
      const chat={id:'chat',cwd:state.cwd,agent:state.agent,selection:{},title:'test',updated:Date.now(),
        messages:[{role:'user',text:original,files:[],nodes:[]},{role:'assistant',text:'示例回复',files:[],nodes:[],progress:{events:[],plan:[]}}]}
      listeners.state({payload:{...state,active:'chat',chats:[chat]}})
      await wait(()=>document.querySelector('.sent .copy'))
      document.querySelector('.sent .copy').click()
      await wait(()=>copied===original && document.querySelector('.sent .lucide-check'))
      document.querySelector('[aria-label="回复另存为"]').click()
      await wait(()=>exported==='示例回复')
      const role={id:'r',name:'demo',agent:'codex',selection:{},duty:'test'}
      const steps=[{id:'a',role:'r',inputs:[]},{id:'b',role:'r',inputs:['a'],control:{kind:'merge'}}]
      const flow={id:'demo',name:'test workflow',steps,context_mode:'economy'}
      listeners.state({payload:{...state,flow:flow.id,library:{roles:[role],flows:[flow]}}})
      await wait(()=>document.querySelector('.context-switch')?.value==='economy')
      const select=value=>{
        const field=document.querySelector('.context-switch')
        field.value=value;field.dispatchEvent(new Event('change',{bubbles:true}))
      }
      select('smart')
      await wait(()=>document.querySelector('.context-switch').value==='smart')
      document.querySelector('.prompts button').click()
      await wait(()=>!document.querySelector('.send').disabled)
      sent=null;document.querySelector('.send').click()
      await wait(()=>sent?.flow==='demo')
      expect(sent.context==='smart'&&!sent.files.length,'wrong context or leaked draft files')
      const workflow={...flow,context_mode:'smart',stages:steps.map(s=>({...s,role}))}
      const deliveries=[{mode:'smart',tokens:582,chars:70,history:0,sources:[],shortened:[],saved:105}]
      const nodes=steps.map((s,i)=>({status:'done',text:'ok',deliveries:i?[]:deliveries}))
      const messages=[chat.messages[0],{...chat.messages[1],nodes}]
      listeners.state({payload:{...state,active:'chat',chats:[{...chat,workflow,messages}]}})
      await wait(()=>document.querySelector('.run-usage')?.textContent.includes('582 tokens'))
      document.querySelector('.trace-head').click()
      await wait(()=>document.querySelector('.run-inspector')?.textContent.includes('本地合并'))
      select('balanced')
      await wait(()=>contextChange?.id==='chat'&&contextChange?.mode==='balanced')
      report('PASS: workflow context, usage, local merge, runtime selection, permissions, copy, export, clipboard, drag, preview, remove, image + 5 file formats, attachment-only send')
    }catch(err){report('FAIL: '+err.message)}
  })
}
const fixtures=Object.fromEntries(Object.entries(samples).map(([k,v])=>[k,Buffer.from(v).toString('base64')]))
const js=`(${init})(${JSON.stringify(fixtures)},${sidebar},${workspace},${activity});`
const allowed=new Map(readdirSync('dist/assets').map(f=>['/assets/'+f,readFileSync('dist/assets/'+f)]))
allowed.set('/fixture.js',js);allowed.set('/',readFileSync('dist/index.html','utf8').replace('<head>','<head><script src="/fixture.js"></script>'))
const server=createServer((req,res)=>{
  if(!allowed.has(req.url)){res.writeHead(404);res.end();return}
  res.setHeader('Content-Type',(req.url==='/'?'text/html':req.url.endsWith('.css')?'text/css':'text/javascript')+';charset=utf-8')
  res.setHeader('Content-Security-Policy',JSON.parse(readFileSync('src-tauri/tauri.conf.json')).app.security.csp)
  res.end(allowed.get(req.url))
});server.listen(0,'127.0.0.1',()=>console.log('http://127.0.0.1:'+server.address().port+'/'))
setTimeout(()=>server.close(),300000).unref()
