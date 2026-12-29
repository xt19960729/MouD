export const names = { codex: 'Codex', dsh: 'DSH', claude: 'Claude Code', gemini: 'Gemini CLI' }
export type Agent = keyof typeof names
export const selectableAgents: Agent[] = ['codex', 'dsh']
export const selectable = (agent:Agent) => selectableAgents.includes(agent)
export type Mode = 'auto' | 'chat' | 'cli'
export type Tool = { id: Agent; path: string|null; chat: string|null; cli: string|null }
export const runtimeSource = (tool?:Tool) => !tool?.path ? null : tool.chat === tool.path ? 'chat' : 'cli'
export type Selection = { model: string | null; effort: string | null }
export type Catalog = {
  refreshing?: boolean
  current: string | null; configured_effort: string | null; notice: string | null
  models: {id: string; name?: string | null; efforts: string[]; default_effort: string | null}[]
}
export type Control =
  | {kind:'task'}
  | {kind:'merge'}
  | {kind:'condition';op:'contains'|'excludes'|'equals'|'prefix';value:string;yes:string;no:string}
  | {kind:'supervisor'}
  | {kind:'revision';target:string;limit:number}
export type ContextMode = 'smart'|'economy'|'balanced'|'full'
export const contextNames: Record<ContextMode,string> = {smart:'无损去重',economy:'精简',balanced:'均衡',full:'长文'}
export type Delivery = {started?:number;mode:ContextMode; chars:number; saved:number; history:number; sources:number[]; shortened:string[]; tokens:number|null}
export type NodeResult = {deliveries?:Delivery[]; decision:string;selected:string[];attempts:{text:string;feedback:string}[];revising:boolean;input_chars:number;status:'skipped'|'waiting'|'running'|'review'|'done'|'failed'|'stopped';text:string;error:string|null;started:number;elapsed:number;reused:boolean;instruction:string;original:string|null}
export type Progress = {
  usage?:number|null; model?:string|null; copied?:boolean
  started:number; elapsed:number; tokens:number|null; context:number|null
  events:{id:string; kind:'note'|'tool'; title:string; state:'running'|'done'|'failed'|'stopped'; detail:string}[]
  plan:{step:string;status:'pending'|'inProgress'|'completed'}[]
}
export type Upload = {name:string;mime:string;data:string}
export type Attachment = {id:string;name:string;mime:string;size:number}
export type Message = { files:Attachment[]; progress:Progress; nodes:NodeResult[]; role: 'user' | 'assistant'; agent?: Agent; text: string; error?: string; pending?: boolean }
export type Role = { id: string; name: string; duty: string; agent: Agent; selection: Selection }
export type Step<T=string> = { id:string; inputs:string[]; x:number; y:number; role:T; note:string; review:boolean; control?:Control; include_question?:boolean; include_ancestors?:boolean; include_history?:boolean; include_attachments?:boolean; exclude_history?:boolean; exclude_attachments?:boolean }
export type Flow = { id: string; name: string; steps: Step[]; context_mode?:ContextMode }
export const localStep = (step: {control?:Control})=>step.control?.kind==='condition'||step.control?.kind==='merge'
export function availableFlow(flow:Flow,roles:Role[]) {
  return flow.steps.every(step=>{
    if(localStep(step))return true
    const role=roles.find(candidate=>candidate.id===step.role)
    return !!role&&selectable(role.agent)
  })
}
export type Snapshot = {id:string; name:string; stages:Step<Role>[]; context_mode?:ContextMode}
export type Change={path:string;kind:'modified'|'added'|'deleted'|'unknown';restored:boolean}
export type Review={key:string;message:number;time:number;partial:boolean;overlap:boolean;size:number;changes:Change[]}
export type Preview={before:string|null;after:string|null;binary:boolean}
export type Chat = {
  reviews?:Review[]
  queue?:{key:string;text:string;files:Attachment[]}[]
  hold?:string|null
  pinned?: boolean
  workflow?: Snapshot | null
  id: string; agent: Agent; cwd: string; title: string; updated: number; handoff?: boolean
  selection: Selection; session?: string; messages: Message[]
}
export type Access = 'read-only'|'workspace-write'
export type Project = {memory?:string;muted?:boolean;path:string; name:string; access:Access}
export type ProjectFile = {name:string; folder:boolean; size:number; modified:number}
export type ViewerTarget =
  | {kind:'web';url:string}
  | {kind:'file';project:string;relative:string}
  | {kind:'html';text:string}
export type ViewerInfo={kind:ViewerTarget['kind'];name:string;url:string}
export type ViewerStatus={url:string;back:boolean;forward:boolean;loading:boolean}
type Viewport={top:number;width:number;height:number}
export type ViewerCommand=
  | {op:'show';bounds:Viewport;url:string;scripts:boolean}
  | {op:'bounds';bounds:Viewport}
  | {op:'zoom';factor:number}
  | {op:'hide'|'reload'|'back'|'forward'|'status'}
export type FileView =
  | {kind:'directory';entries:ProjectFile[];limited:boolean}
  | {kind:'text';data:string;clipped:boolean}
  | {kind:'image';data:string}
  | {kind:'pdf';data:string}
  | {kind:'unsupported'}
export type Data = { flow:string|null; preferences: Partial<Record<Agent, Selection>>; cwd: string; agent: Agent; active: string | null; projects:Project[]; chats: Chat[] }
export type State = Data & {
  quiet?:boolean
  modes: Partial<Record<Agent,Mode>>
  file: string; restricted: boolean
  library: {roles:Role[];flows:Flow[]}; catalogs: Partial<Record<Agent,Catalog>>; tools: Tool[]; runs:Record<string,{status:string}>; maximized: boolean; warning?: string }
export type Action =
  | {type:'memory';path:string;text:string;muted:boolean;previous:string}
  | {type:'quiet';quiet:boolean}
  | {type:'rollback';path:string;key:string;index:number|null}
  | {type:'queue';id:string;key:string;op:'remove'|'up'|'pause'|'resume'}
  | { type:'mode'; agent: Agent; mode: Mode }
  | { type:'studio' }
  | { type:'context'; id:string; mode:ContextMode }
  | { type:'role'; role:Role }
  | { type:'flow'; flow:Flow }
  | { type:'remove'; kind:'flow'|'role'; id:string }
  | { type:'decide'; id:string; turn:number; node:string; decision:'approve'|'cancel'; text?:string }
  | { type:'fork'; id:string; message:number; node:string; instruction:string }
  | { type:'retry'|'stop'|'popout'; id:string }
  | { type: 'state' | 'testnotice' | 'pick' | 'scan' | 'minimize' | 'maximize' | 'close' }
  | { type:'project'; path:string }
  | { type:'remove_project'; path:string; purge:boolean; expected:number }
  | { type:'access'; id:string|null; path:string; access:Access }
  | { type: 'new'; flow?:string; agent: Agent }
  | { type:'pin'; id:string; pinned:boolean }
  | { type: 'open' | 'delete'; id: string }
  | { type: 'rename'; id: string; title: string }
  | { type: 'select'; id: string | null; agent: Agent; selection: Selection }
  | { type: 'switch'; id: string; agent: Agent }
  | { type: 'send'; queue?:boolean; source:Exclude<Mode,'auto'>|null; context?:ContextMode; path:string; access:Access; flow?:string; files?:Upload[]; retry?:boolean; text: string; id: string | null; agent: Agent }
export type Bridge = {
  viewer:(request:ViewerTarget)=>Promise<void>
  viewerRead:()=>Promise<FileView>
  viewerControl:(action:ViewerCommand)=>Promise<ViewerStatus>
  previewChange:(project:string,key:string,index:number)=>Promise<Preview>
  browse: (project:string,relative:string)=>Promise<FileView>
  exportText:(text:string,code:boolean)=>Promise<boolean>
  attachment:(id:string)=>Promise<string>
  references:()=>Promise<string[]>
  act: (action: Action) => Promise<void>
  subscribe: (cb: (state: State) => void) => () => void
}
