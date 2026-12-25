import {mkdirSync, copyFileSync,existsSync,globSync} from 'node:fs'
mkdirSync('release',{recursive:true})
const target='src-tauri/target/release/'
copyFileSync(target+'tide.exe','release/Tide.exe')
const loader=globSync(target+'build/webview2-com-sys*/**/out/x64/WebView2Loader.dll')[0]
if(loader && existsSync(loader)) copyFileSync(loader,'release/WebView2Loader.dll')

