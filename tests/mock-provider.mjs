// Loopback-only fixture for the optional real CLI transport test. No account or external requests.
import {createServer} from 'node:http'
const name=process.env.TIDE_TEST_NAME
if(!/^tide-check-[0-9a-f-]{36}$/.test(name))throw Error("expected temporary test file name")
let calls=0
const server=createServer(async (req,res)=>{
  if(!req.url.endsWith('/responses')){res.writeHead(404);res.end();return}
  if(req.headers.authorization!=='Bearer tide-local-fixture-token'){
    res.writeHead(401);res.end(JSON.stringify({error:{message:'missing test authorization'}}));return
  }
  const body=[]
  for await (const chunk of req) body.push(chunk)
  const {input}=JSON.parse(Buffer.concat(body).toString())
  const continuation = input.at(-1)?.type?.endsWith('_call_output')
  if(!continuation && calls!==1){
    const content=input.filter(m=>m.role==='user').flatMap(m=>m.content)
    const image=content.some(c=>c.type==='input_image' && /^data:image\/[^;]+;base64,.{100}/.test(c.image_url))
    const doc=content.some(c=>c.type==='input_text' && c.text.includes('tide-test-document-426'))
    if(!image||!doc){res.writeHead(400);res.end(JSON.stringify({error:{message:'missing attachment: image='+image+' text='+doc}}));return}
  }
  if(!continuation) calls++
  const id='msg_'+calls,rid='resp_'+calls+(continuation?'_final':'')
  const chunks=['收到',`第${calls}轮`,'。']
  const message={id,type:'message',role:'assistant',phase:'final_answer',status:'in_progress',content:[]}
  const response={id:rid,object:'response',model:'gpt-5',created_at:1750000000,status:'in_progress',output:[]}
  res.writeHead(200,{'Content-Type':'text/event-stream','Cache-Control':'no-cache','Connection':'close'})
  let seq=0
  const event=(type,fields)=>res.write(`event: ${type}\ndata: ${JSON.stringify({type,sequence_number:seq++,...fields})}\n\n`)
  event('response.created',{response})
  if(!continuation && calls <= 2){
    const patch = '*** Begin Patch\n*** Add File: '+name+'-'+calls+'.txt\n+tide-fixture-file\n*** End Patch'
    const tool={id:'tool_'+calls,call_id:'call_'+calls,name:'apply_patch',status:'completed',
      type:'custom_tool_call',input:patch}
    event('response.output_item.added',{output_index:0,item:tool})
    event('response.output_item.done',{output_index:0,item:tool})
    event('response.completed',{response:{...response,status:'completed',output:[tool],usage:{input_tokens:9,output_tokens:6,total_tokens:15}}})
    res.end()
    return
  }
  event('response.output_item.added',{output_index:0,item:message})
  event('response.content_part.added',{output_index:0,item_id:id,content_index:0,part:{type:'output_text',text:'',annotations:[]}})
  for(const delta of chunks){
    event('response.output_text.delta',{item_id:id,output_index:0,content_index:0,delta})
    await new Promise(r=>setTimeout(r,160))
  }
  const text=chunks.join(''),part={type:'output_text',text,annotations:[]}
  event('response.output_text.done',{item_id:id,output_index:0,content_index:0,text})
  event('response.content_part.done',{item_id:id,output_index:0,content_index:0,part})
  const item={...message,status:'completed',content:[part]}
  event('response.output_item.done',{output_index:0,item})
  event('response.completed',{response:{...response,status:'completed',output:[item],usage:{input_tokens:9,output_tokens:6,total_tokens:15}}})
  res.end()
})
server.listen(0,'127.0.0.1',()=>console.log(server.address().port))
process.stdin.resume();process.stdin.on('end',()=>server.close());setTimeout(()=>process.exit(0),90000).unref()
