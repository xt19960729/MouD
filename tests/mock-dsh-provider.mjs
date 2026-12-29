// Loopback-only OpenAI-compatible endpoint for DSH's pi-ai plugin.
import {createServer} from 'node:http'
let calls = 0
let release
process.stdin.on('data',()=>release?.())
const server = createServer(async (req, res) => {
  if (req.url !== '/v1/chat/completions' || req.headers.authorization !== 'Bearer tide-fixture') {
    res.writeHead(401);res.end();return
  }
  const chunks = []
  for await (const chunk of req) chunks.push(chunk)
  const {model, messages} = JSON.parse(Buffer.concat(chunks).toString())
  const data = JSON.stringify(messages)
  if(model !== 'tide-test' || !data.includes('fixture-first') ||
      (calls === 1 && messages.at(-1).role !== "tool" && (!data.includes('fixture-second') || !data.includes('回复1')))) {
    res.writeHead(400);res.end(JSON.stringify({error:{message:'fixture context mismatch'}}));return
  }
  const ending = messages.at(-1).role === 'tool'
  if(!ending) calls++
  res.writeHead(200, {'Content-Type':'text/event-stream','Cache-Control':'no-cache','Connection':'close'})
  const emit = (delta,finish_reason=null) => res.write('data: '+JSON.stringify({
    id:'chatcmpl-test'+calls,object:'chat.completion.chunk',created:1750000000,model,
    choices:[{index:0,delta,finish_reason}],
    ...(finish_reason?{usage:{prompt_tokens:9,completion_tokens:6,total_tokens:15}}:{})
  })+'\n\n')
  emit({role:'assistant',content:''})
  if(!ending) {
    const paths = ['result-'+(calls-1)+'.txt']
    if(calls===2) paths.push('../outside.txt')
    emit({tool_calls:paths.map((file_path,index)=>({
      index,id:'call_'+calls+'_'+index,type:'function',
      function:{name:'write',arguments:JSON.stringify({file_path,content:'tide-fixture-file'})}
    }))})
    emit({},'tool_calls')
    res.end('data: [DONE]\n\n')
    return
  }
  emit({content:'回复'})
  // The final bytes are gated on Tide receiving the prefix in the live callback.
  await new Promise(resolve=>{
    const timer = setTimeout(()=>{res.destroy(); resolve()}, 10000)
    release = ()=>{ clearTimeout(timer); resolve() }
  })
  release = undefined
  emit({content:String(calls)})
  emit({},'stop')
  res.end('data: [DONE]\n\n')
})
server.listen(0,'127.0.0.1',()=>console.log(server.address().port))
process.stdin.resume()
process.stdin.on('end',()=>server.close())
setTimeout(()=>process.exit(0),90000).unref()
