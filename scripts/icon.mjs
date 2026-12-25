import {readFileSync,writeFileSync,mkdirSync} from 'node:fs'
import {Resvg} from '@resvg/resvg-js'
const svg=readFileSync('resources/mark.svg','utf8').replace('viewBox="0 0 40 40"','width="256" height="256" viewBox="-5 -5 50 50"').replace('<defs>', '<rect x="-5" y="-5" width="50" height="50" rx="12" fill="#141b20"/><defs>')
const png=new Resvg(svg).render().asPng()
const header=Buffer.from('00000100010000000000010020000000000016000000','hex')
header.writeUInt32LE(png.length,14)
mkdirSync('src-tauri/icons',{recursive:true})
writeFileSync('src-tauri/icons/icon.ico',Buffer.concat([header,png]))
writeFileSync('src-tauri/icons/icon.png',png)
