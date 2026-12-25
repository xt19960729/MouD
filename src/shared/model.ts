export const names = { codex: 'Codex', claude: 'Claude Code', gemini: 'Gemini CLI' }
export type Agent = keyof typeof names
export type Tool = { id: Agent; path?: string }
export type Selection = { model: string | null; effort: string | null }
export type Catalog = {
  current: string | null; configured_effort: string | null; notice: string | null
  models: {id: string; efforts: string[]; default_effort: string | null}[]
}
export type NodeResult = {status:'waiting'|'running'|'done'|'failed'|'stopped';text:string;error:string|null}
export type Progress = {
  started:number; elapsed:number; tokens:number|null; context:number|null
  events:{id:string; kind:'note'|'tool'; title:string; state:'running'|'done'|'failed'|'stopped'; detail:string}[]
  plan:{step:string;status:'pending'|'inProgress'|'completed'}[]
}
export type Upload = {name:string;mime:string;data:string}
export type Attachment = {id:string;name:string;mime:string;size:number}
export type Message = { files:Attachment[]; progress:Progress; nodes:NodeResult[]; role: 'user' | 'assistant'; text: string; error?: string; pending?: boolean }
export type Role = { id: string; name: string; duty: string; agent: Agent; selection: Selection }
export type Step<T=string> = { id:string; inputs:string[]; x:number; y:number; role:T; note:string }
export type Flow = { id: string; name: string; steps: Step[] }
export type Snapshot = {id:string; name:string; stages:Step<Role>[]}
export type Chat = {
  workflow?: Snapshot | null
  id: string; agent: Agent; cwd: string; title: string; updated: number
  selection: Selection; session?: string; messages: Message[]
}
export type Data = { flow:string|null; preferences: Partial<Record<Agent, Selection>>; cwd: string; agent: Agent; active: string | null; chats: Chat[] }
export type State = Data & {
  library: {roles:Role[];flows:Flow[]}; catalogs: Partial<Record<Agent,Catalog>>; tools: Tool[]; running?: string; status?: string; maximized: boolean; warning?: string }
export type Action =
  | { type:'studio' }
  | { type:'role'; role:Role }
  | { type:'flow'; flow:Flow }
  | { type:'remove'; kind:'flow'|'role'; id:string }
  | { type:'retry'; id:string }
  | { type: 'state' | 'pick' | 'scan' | 'stop' | 'minimize' | 'maximize' | 'close' }
  | { type: 'new'; flow?:string; agent: Agent }
  | { type: 'open' | 'delete'; id: string }
  | { type: 'rename'; id: string; title: string }
  | { type: 'select'; id: string | null; agent: Agent; selection: Selection }
  | { type: 'send'; flow?:string; files?:Upload[]; retry?:boolean; text: string; id: string | null; agent: Agent }
export type Bridge = {
  attachment:(id:string)=>Promise<string>
  references:()=>Promise<string[]>
  act: (action: Action) => Promise<void>
  subscribe: (cb: (state: State) => void) => () => void
}
