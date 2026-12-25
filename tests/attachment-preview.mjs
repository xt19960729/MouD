// Run `npm run ui` and `node tests/attachment-preview.mjs`, then open the printed loopback URL.
// Exercises the production UI against a fake Tauri bridge, with generated files only.
import {readFileSync,readdirSync} from 'node:fs'
import {createServer} from 'node:http'
import {zipSync,strToU8} from 'fflate'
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
function init(fixtures){
  const listeners={},state={active:null,cwd:'D:/Example',agent:'codex',tools:[{id:'codex',path:'test'}],preferences:{},catalogs:{},library:{flows:[],roles:[]},chats:[]}
  const expect=(value,desc)=>{if(!value)throw Error(desc)}
  const wait=async predicate=>{for(let i=0;i<300;i++){if(predicate())return;await new Promise(r=>setTimeout(r,50))}throw Error(document.querySelector('.toast')?.textContent||'timeout')}
  const status=document.createElement('div');status.style='position:fixed;top:50px;left:10px;color:yellow;background:black;z-index:100;max-width:96%'
  const report=text=>{status.textContent=text;document.title=text;document.body.append(status)}
  let sent
  window.__TAURI__={event:{listen:async(name,fn)=>{listeners[name]=fn;return ()=>{}}},core:{invoke:async(name,{action})=>{
    if(action.type==='state')listeners.state({payload:state})
    if(action.type==='send')sent=action
  }}}
  window.addEventListener('load',async()=>{
    try {
      report('Running test');await wait(()=>document.querySelector('.composer textarea'))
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
      report('PASS: clipboard, drag, preview, remove, image + 5 file formats, attachment-only send')
    }catch(err){report('FAIL: '+err.message)}
  })
}
const js=`(${init})(${JSON.stringify(Object.fromEntries(Object.entries(samples).map(([k,v])=>[k,Buffer.from(v).toString('base64')])))});`
const allowed=new Map(readdirSync('dist/assets').map(f=>['/assets/'+f,readFileSync('dist/assets/'+f)]))
allowed.set('/fixture.js',js);allowed.set('/',readFileSync('dist/index.html','utf8').replace('<head>','<head><script src="/fixture.js"></script>'))
const server=createServer((req,res)=>{
  if(!allowed.has(req.url)){res.writeHead(404);res.end();return}
  res.setHeader('Content-Type',(req.url==='/'?'text/html':req.url.endsWith('.css')?'text/css':'text/javascript')+';charset=utf-8')
  res.setHeader('Content-Security-Policy',JSON.parse(readFileSync('src-tauri/tauri.conf.json')).app.security.csp)
  res.end(allowed.get(req.url))
});server.listen(0,'127.0.0.1',()=>console.log('http://127.0.0.1:'+server.address().port+'/'))
setTimeout(()=>server.close(),300000).unref()
