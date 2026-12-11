// ---- Power: tiles + two 24 h line charts
function drawChart(id, points, key, unit, max) {
  const c = $(id), dpr = window.devicePixelRatio || 1, w = c.clientWidth, h = c.clientHeight;
  if (!w) return;
  c.width = w * dpr; c.height = h * dpr;
  const g = c.getContext('2d'); g.scale(dpr, dpr);
  const css = getComputedStyle(document.documentElement);
  const ink = css.getPropertyValue('--ink').trim(), faint = css.getPropertyValue('--faint').trim(), line = css.getPropertyValue('--line-strong').trim();
  const L = 34, R = 6, T = 18, B = 20, pw = w - L - R, ph = h - T - B;
  const now = Date.now() / 1000, t0 = now - 86400;
  const top = max || Math.max(1, Math.ceil(Math.max(...points.map((p) => p[key]), 0) * 1.15));
  g.font = '11px system-ui, sans-serif'; g.fillStyle = faint; g.strokeStyle = line; g.lineWidth = 1;
  for (let i = 0; i <= 2; i++) {            // horizontal grid + value labels
    const y = T + ph - ph * i / 2;
    g.beginPath(); g.moveTo(L, y + .5); g.lineTo(w - R, y + .5); g.stroke();
    g.textAlign = 'right'; g.fillText((top * i / 2).toFixed(top < 10 ? 1 : 0), L - 6, y + 4);
  }
  g.textAlign = 'center';
  for (const hrs of [24, 18, 12, 6, 0]) g.fillText(hrs ? '-' + hrs + ' h' : 'now', Math.min(w - R - 10, Math.max(L + 14, L + pw * (1 - hrs / 24))), h - 5);
  if (!points.length) { g.textAlign = 'center'; g.fillText('No samples yet', L + pw / 2, T + ph / 2); return; }
  g.strokeStyle = ink; g.lineWidth = 1.75; g.lineJoin = 'round'; g.beginPath();
  let prev = null;
  for (const p of points) {
    const x = L + pw * (p.t - t0) / 86400, y = T + ph - ph * Math.min(1, p[key] / top);
    // A gap of more than 5 minutes (device was off) breaks the line instead of bridging it.
    if (prev === null || p.t - prev > 300) g.moveTo(x, y); else g.lineTo(x, y);
    prev = p.t;
  }
  g.stroke();
  const last = points[points.length - 1];
  g.fillStyle = ink; g.textAlign = 'right';
  g.fillText("now " + last[key].toFixed(1) + " " + unit, w - R, 11);
}
$('travel_on').addEventListener('change', async () => {
  const on = $('travel_on').checked;
  if (!await save('/api/guards', { travel_mode: on }, on ? 'Travel mode on' : 'Travel mode off')) $('travel_on').checked = !on;
});
LOADERS.power = async () => {
  const g = await api('/api/guards');
  if (idle('travel_on')) $('travel_on').checked = !!g.travel_mode;
  const p = await api('/api/power');
  $('power_none').hidden = p.now.available; $('power_live').hidden = !p.now.available;
  if (!p.now.available) return;
  const n = p.now;
  $('power_tiles').replaceChildren(
    tile('Battery', Math.round(n.percent) + '%'), tile('Power draw', n.watts.toFixed(1) + ' W'),
    tile(n.charging ? 'Status' : 'Time left', n.charging ? 'Charging' : (p.runtime || '–')),
    tile('Voltage', n.voltage.toFixed(2) + ' V'), tile('Current', Math.abs(n.current_a).toFixed(2) + ' A'), tile('Charge cycles', String(n.cycles)));
  drawChart('chart_w', p.history, 'w', 'W');
  drawChart('chart_pct', p.history, 'pct', '%', 100);
};
wirePrefs();

