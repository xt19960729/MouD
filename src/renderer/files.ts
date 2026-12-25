import type {Upload} from '../shared/model'
const MB=1024*1024
const MAX_TEXT=192*1024
const encoder=new TextEncoder()
export type DraftFile=Upload & {size:number;id:string}
export function validateFiles(files:DraftFile[]){
  if(files.length>8)throw Error('每次最多添加 8 个附件')
  if(files.reduce((n,f)=>n+f.size,0)>12*MB)throw Error('附件合计不能超过 12 MB')
  if(files.reduce((n,f)=>n+(f.mime==='text/plain'?f.size:0),0)>MAX_TEXT)throw Error('附件正文合计超过 192 KB，请拆分文件')
}
function base64(blob:Blob){
  return new Promise<string>((resolve,reject)=>{
    const reader=new FileReader()
    reader.onerror=()=>reject(Error('无法读取图片'))
    reader.onload=()=>resolve(String(reader.result).split(',')[1]);reader.readAsDataURL(blob)
  })
}
async function image(file:File):Promise<DraftFile>{
  const bitmap=await createImageBitmap(file).catch(()=>{throw Error('无法解码图片，请转成 PNG 或 JPG')})
  try {
    // Re-encode the visible frame only; omit embedded metadata and normalize orientation.
    const scale=Math.min(1,4096/Math.max(bitmap.width,bitmap.height))
    const canvas=document.createElement('canvas')
    canvas.width=Math.max(1,Math.round(bitmap.width*scale));canvas.height=Math.max(1,Math.round(bitmap.height*scale))
    const ctx=canvas.getContext('2d');if(!ctx)throw Error('图片处理失败')
    ctx.drawImage(bitmap,0,0,canvas.width,canvas.height)
    const encode=(mime:string)=>new Promise<Blob>((resolve,reject)=>canvas.toBlob(b=>b?resolve(b):reject(Error('图片处理失败')),mime,.91))
    let blob=await encode(file.type==='image/jpeg'?'image/jpeg':'image/png')
    if(blob.size>5*MB)blob=await encode('image/webp')
    if(blob.size>5*MB)throw Error('图片压缩后仍超过 5 MB，请裁剪后重试')
    return {id:crypto.randomUUID(),name:file.name||'截图.png',size:blob.size,mime:blob.type,data:await base64(blob)}
  }finally{bitmap.close()}
}
async function pdfText(bytes:Uint8Array){
  const [pdf,worker]=await Promise.all([import('pdfjs-dist'),import('pdfjs-dist/build/pdf.worker.min.mjs?url')])
  pdf.GlobalWorkerOptions.workerSrc=worker.default
  const task=pdf.getDocument({data:bytes,isEvalSupported:false,useWasm:false,disableFontFace:true})
  try{
    const doc=await task.promise
    if(doc.numPages>120)throw Error('PDF 超过 120 页，请先拆分')
    const pages=[];let size=0
    for(let i=1;i<=doc.numPages;i++){
      const page=await doc.getPage(i)
      const {items}=await page.getTextContent()
      const text=items.map(item=>'str' in item?item.str+(item.hasEOL?'\n':' '):'').join('').trim()
      page.cleanup()
      if(text){pages.push(`第 ${i} 页\n${text}`);size+=encoder.encode(text).length}
      if(size>MAX_TEXT)throw Error('PDF 文字超过 192 KB，请拆分')
    }
    if(!pages.length)throw Error('未找到可复制的 PDF 文字，扫描件请以截图发送')
    return pages.join('\n\n')
  }catch(e){
    if(e instanceof Error && e.name==='Error')throw e
    throw Error('无法读取 PDF，请检查是否加密或损坏')
  }finally{await task.destroy()}
}
async function officeText(bytes:Uint8Array,ext:string){
  const {unzipSync}=await import('fflate')
  const pattern=ext==='docx'?/^word\/document\.xml$/:ext==='pptx'?/^ppt\/slides\/slide\d+\.xml$/:/^xl\/(sharedStrings|worksheets\/sheet\d+)\.xml$/
  let expanded=0,count=0
  const parts=unzipSync(bytes,{filter:entry=>{
    if(!pattern.test(entry.name))return false
    expanded+=entry.originalSize
    if(++count>200||expanded>12*MB)throw Error('解压后的文档过大，请先拆分')
    return true
  }})
  const xml=(name:string)=>{
    const raw=new TextDecoder().decode(parts[name])
    if(/<!DOCTYPE/i.test(raw))throw Error('文档格式不支持')
    const doc=new DOMParser().parseFromString(raw,'application/xml')
    if(doc.querySelector('parsererror'))throw Error('文档内容损坏')
    return doc
  }
  const all=(root:Document|Element,tag:string)=>Array.from(root.getElementsByTagNameNS('*',tag))
  const text=(root:Element)=>all(root,'t').map(t=>t.textContent).join('')
  const shared='xl/sharedStrings.xml'
  const strings=parts[shared]?all(xml(shared),'si').map(text):[]
  const names=Object.keys(parts).filter(n=>n!==shared).sort((a,b)=>a.localeCompare(b,'en',{numeric:true}))
  let size=0
  const lines:string[]=[]
  function account(s:string){
    size+=encoder.encode(s).length+1
    if(size>MAX_TEXT)throw Error('文档文字超过 192 KB，请拆分')
  }
  function add(s:string){if(s.trim()){account(s);lines.push(s)}}
  for(const name of names){
    const doc=xml(name)
    if(ext==='xlsx'){
      const before=lines.length
      for(const row of all(doc,'row')){
        const cells=[]
        for(const c of all(row,'c')){
          const v=all(c,'v')[0]?.textContent??''
          const type=c.getAttribute('t')
          const value=type==='s'?strings[Number(v)]:type==='inlineStr'?text(c):v||all(c,'f')[0]?.textContent
          if(value){const cell=`${c.getAttribute('r')||''}: ${value}`;account(cell);cells.push(cell)}
        }
        if(cells.length)lines.push(cells.join('\t'))
      }
      if(lines.length>before)lines.splice(before,0,`工作表 ${name.match(/\d+/)?.[0]}`)
    }else{
      const paragraphs=all(doc,'p').map(text).filter(p=>p.trim())
      if(ext==='pptx'&&paragraphs.length)add(`幻灯片 ${name.match(/\d+/)?.[0]}`)
      paragraphs.forEach(add)
    }
  }
  return lines.join('\n')
}
export async function prepareFile(file:File):Promise<DraftFile>{
  if(!file.size)throw Error('空文件或文件夹无法发送')
  if(file.size>20*MB)throw Error('原文件超过 20 MB，请先拆分或压缩')
  const ext=file.name.toLowerCase().split('.').pop()??''
  if(/^(png|jpe?g|webp|bmp|gif|avif)$/.test(ext)||/^image\/(png|jpeg|webp|bmp|gif|avif)$/.test(file.type))return image(file)
  const bytes=new Uint8Array(await file.arrayBuffer())
  let data:string
  if(ext==='pdf'||file.type==='application/pdf')data=await pdfText(bytes)
  else if(['docx','xlsx','pptx'].includes(ext)){
    try{data=await officeText(bytes,ext)}catch(e){
      if(e instanceof Error&&/[\u4e00-\u9fff]/.test(e.message))throw e
      throw Error('无法读取 Office 文档，请检查文件是否加密或损坏')
    }
  }
  else {
    if(/^(doc|xls|ppt|zip|rar|7z|exe|dll|mp[34]|mov|avi|wav|heic)$/.test(ext))throw Error('暂不支持此格式，请转成文本、图片、PDF 或新版 Office 文档')
    if(bytes.length>MAX_TEXT*2+2)throw Error('文字文件过大，请拆分至 192 KB 以内')
    const encoding=bytes[0]===255&&bytes[1]===254?'utf-16le':bytes[0]===254&&bytes[1]===255?'utf-16be':'utf-8'
    try{data=new TextDecoder(encoding,{fatal:true}).decode(bytes)}catch{throw Error('不是可读取的文本，请另存为 UTF-8 后重试')}
    if(/[\x00-\x08\x0e-\x1f]/.test(data))throw Error('不支持二进制文件，请改用文本、图片或文档')
  }
  if(!data.trim())throw Error('没有可发送的文字内容')
  const result={id:crypto.randomUUID(),name:file.name,size:encoder.encode(data).length,mime:'text/plain',data}
  validateFiles([result]);return result
}
