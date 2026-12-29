import { useEffect, useRef } from 'react'
import type { Agent } from '../shared/model'

export function AgentIcon({ agent, size=20 }: { agent: Agent; size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 32 32" aria-hidden="true" fill="none">
    {agent === 'codex' ? <g stroke="currentColor" strokeWidth="2.05" strokeLinejoin="round">
      {Array.from({length:6}, (_,i) => <path key={i} transform={`rotate(${i*60},16,16)`}
        d="M12 18.31V9.08A6.88 6.88 0 0 1 25.1 6.16M12 9.08l8-4.62" />)}
    </g> : agent === 'dsh' ? <g stroke="currentColor" strokeWidth="2" strokeLinejoin="round">
      <path d="M6 5h9a11 11 0 0 1 0 22H6z"/><path d="M13 10h2a6 6 0 0 1 0 12h-2z"/>
    </g> : agent === 'claude' ? <g stroke="#E88D66" strokeWidth="3.45" strokeLinecap="round">
      {Array.from({length:12}, (_,i) => <path key={i} transform={`rotate(${i*30+12},16,16)`} d={`M16 16L${i%2?15.6:16.5} ${i%3?3:2}`} />)}
    </g> : <>
      <defs><linearGradient id="gem" x1="0.16" y1="0" x2="0.74" y2="1"><stop stopColor="#ed8a95"/><stop offset="0.45" stopColor="#9487fa"/><stop offset="1" stopColor="#55b6ff"/></linearGradient></defs>
      <path fill="url(#gem)" d="M16 0C18 10 22 14 32 16C22 18 18 22 16 32C14 22 10 18 0 16C10 14 14 10 16 0"/>
    </>}
  </svg>
}

// A static, resolution-independent drawing of two interleaved tidal ribbons.
export function Wave() {
  const ref = useRef<HTMLCanvasElement>(null)
  useEffect(() => {
    const canvas = ref.current!
    const c = canvas.getContext('2d')!
    c.setTransform(2,0,0,2,0,0)
    c.clearRect(0,0,900,200)
    let seed = 9821
    const random = () => ((seed = (seed * 16807) % 2147483647) / 2147483647)
    const bell = (v: number, center: number, width: number) => Math.exp(-(((v-center)/width)**2))
    for (let k=0; k<2; k++) {
      const gradient = c.createLinearGradient(0,0,900,0)
      const stops = k === 1 ? ['#53e6c400','#41d4c0','#81ffe3','#60e4df','#6ba4f5','#6799f500'] :
        ['#5e7ae200','#5f95ff','#51becb','#3ef3c9','#56c2e7','#5dd4fc00']
      stops.forEach((color,i) => gradient.addColorStop(i/5, color))
      c.strokeStyle = c.fillStyle = gradient
      const y = (x: number, t: number) => k === 1 ?
        111 + 15*bell(x,205,72) - (80-70*t)*bell(x,350+117*t,87+55*t) + (37-6*t)*bell(x,488+109*t,95) - (32-17*t)*bell(x,637+123*t,72) + 12*t :
        116 - (37-15*t)*bell(x,237+90*t,76) + 30*bell(x,379+113*t,91) - (62-41*t)*bell(x,539+92*t,98) + 13*bell(x,692+22*t,74) + 7*t
      for (let i=0; i<56; i++) {
        const t = i/55
        c.beginPath()
        c.lineWidth = i === 0 ? 1.5 : 0.72
        c.globalAlpha = (k ? 0.61 : 0.37) * (1-0.84*Math.sqrt(t))
        for (let x=0; x<901; x+=2) c.lineTo(x,y(x,t))
        c.stroke()
      }
      for (let i=0; i<2500; i++) {
        const x = 900*random(), t = random()**2
        c.globalAlpha = (0.1+0.8*random())*(1-t*0.66)
        c.beginPath()
        c.arc(x,y(x,t) + (random()-0.5)*(12+random()**3*115),0.15+random()**3*0.87,0,Math.PI*2)
        c.fill()
      }
    }
  }, [])
  return <canvas aria-hidden="true" ref={ref} width="1800" height="400" className="wave"/>
}
