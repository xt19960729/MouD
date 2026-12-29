import {relative} from 'node:path'
// A Tide-only Cordis entry. Standard ACP may publish only committed blocks.
// Forward live public text on the same ordered pipe, never reasoning or tool input.
export const name = 'tide-live-text'
export function apply(ctx) {
  // DSH persists permission events in the session. The process default alone
  // cannot revoke an earlier workspace-write grant on session/resume.
  const mode = process.env.TIDE_DSH_ACCESS === 'workspace-write' ? 'workspace-write' : 'read-only'
  ctx.inject(['permissionPresets', 'sandboxPolicy'], scope => {
    scope.on('agent/created', ({agent}) => {
      const session = agent.session
      scope.permissionPresets.set(session, mode)
      const policy = scope.sandboxPolicy.resolve({session})
      if (policy.mode !== mode || relative(process.cwd(), policy.workspaceRoot) ||
          (mode === 'workspace-write' && policy.additionalWritableRoots?.length)) return
      process.stdout.write(JSON.stringify({
        jsonrpc:'2.0', method:'_tide/access', params:{sessionId:session.id, mode}
      }) + '\n')
    }, {global:true})
  })
  // Only numeric totals cross the pipe. A missing usage report makes the
  // session total unknown, not zero. The waterfall must always continue.
  const totals = new Map()
  ctx.on('agent/request-finish', ({agent, usage}, next) => {
    const sessionId = agent.session.id
    const prior = totals.get(sessionId) ?? 0
    const count = usage?.totalTokens
    const total = Number.isSafeInteger(count) && count > 0 ? prior + count : NaN
    totals.set(sessionId, total)
    process.stdout.write(JSON.stringify({
      jsonrpc:'2.0', method:'_tide/usage', params:{sessionId,total}
    }) + '\n')
    return next()
  }, {global:true})
  const active = new Map()
  ctx.on('agent/assistant-stream', ({ agent, frame }) => {
    const sessionId = agent.session.id
    const attempt = frame.attemptId
    const send = (kind, text) => process.stdout.write(JSON.stringify({
      jsonrpc: '2.0', method: '_tide/stream', params: { sessionId, attempt, kind, text }
    }) + '\n')
    if (frame.type === 'start') {
      const state = { buffer: '', timer: null, first: true, thinking: false }
      state.flush = () => {
        clearTimeout(state.timer)
        state.timer = null
        if (state.buffer) send('text', state.buffer)
        state.buffer = ''
      }
      active.set(attempt, state)
      send('start')
      return
    }
    const state = active.get(attempt)
    if (!state) return
    if (frame.type === 'end') {
      state.flush()
      if (frame.outcome?.eventType !== 'assistant/message') send('discard')
      active.delete(attempt)
      return
    }
    const chunk = frame.chunk
    if (chunk?.type === 'reasoning-delta' && !state.thinking && state.first) {
      state.thinking = true
      send('thinking')
    } else if (chunk?.type === 'text-delta' && typeof chunk.text === 'string' && chunk.text) {
      state.buffer += chunk.text
      if (state.first) state.flush()
      else state.timer ??= setTimeout(state.flush, 32)
      state.first = false
    }
  }, { global: true })
  ctx.effect(() => () => {
    for (const state of active.values()) clearTimeout(state.timer)
    active.clear()
  })
}
