import { t, tj } from '../shared/i18n';
/** Petit graphique en ligne (SVG fait main, aucune dépendance). */
export function LineChart(props: { points: { t: number; v: number | null }[]; max: number; color: string; unit: string; height?: number; label: string; valueText?: string }) {
  const W = 600;
  const H = props.height ?? 120;
  const pad = 2;
  const pts = props.points;
  const span = 5 * 60_000; // 5 minutes affichées
  const now = pts.length ? pts[pts.length - 1]!.t : Date.now();
  const x = (t: number) => W - ((now - t) / span) * W;
  const y = (v: number) => H - pad - (Math.min(v, props.max) / props.max) * (H - 2 * pad);
  const segs: string[] = [];
  let cur: string[] = [];
  for (const p of pts) {
    if (p.v === null) {
      if (cur.length) segs.push(cur.join(' '));
      cur = [];
      continue;
    }
    cur.push(`${x(p.t).toFixed(1)},${y(p.v).toFixed(1)}`);
  }
  if (cur.length) segs.push(cur.join(' '));
  const last = pts[pts.length - 1]?.v ?? null; // valeur actuelle : un serveur éteint affiche « — », pas sa dernière mesure

  return (
    <div className="chart">
      <div className="row" style={{ alignItems: 'baseline' }}>
        <span className="muted small grow">{props.label}</span>
        <b style={{ color: props.color, fontSize: 18 }}>{props.valueText ?? (last === null ? '—' : `${Math.round(last)} ${props.unit}`)}</b>
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" style={{ width: '100%', height: H, display: 'block' }}>
        {[0.25, 0.5, 0.75].map((f) => (
          <line key={f} x1={0} x2={W} y1={H * f} y2={H * f} stroke="var(--line)" strokeWidth={1} vectorEffect="non-scaling-stroke" />
        ))}
        {segs.map((s, i) => {
          const first = s.split(' ')[0]!.split(',')[0];
          const lastX = s.split(' ').pop()!.split(',')[0];
          return (
            <g key={i}>
              <polygon points={`${first},${H} ${s} ${lastX},${H}`} fill={props.color} opacity={0.15} />
              <polyline points={s} fill="none" stroke={props.color} strokeWidth={2} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
            </g>
          );
        })}
      </svg>
      <div className="row muted" style={{ fontSize: 11 }}>
        <span className="grow">{t('il y a 5 min')}</span>
        <span>{tj('maintenant (échelle : {0} {1})', props.max, props.unit)}</span>
      </div>
    </div>
  );
}
