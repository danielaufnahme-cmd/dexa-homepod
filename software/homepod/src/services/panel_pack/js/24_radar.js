// ---- Radar: live arc, automation switches, pet log, sleep log
const RADAR_LABELS = {
  camera_gate: ['Camera power gate', 'Heavy camera work stops while the room is empty'],
  desk_sleep: ['Desk sleep', 'Put the screen to sleep when the desk has been empty for two minutes'],
  dark_wake: ['Dark-room wake', 'Wake as a dim night clock when someone comes into a dark room'],
  distance_ui: ['Distance-aware screen', 'Bigger clock from afar, touch controls up close'],
  follow_me_music: ['Follow-me music', 'Pause when you leave, resume when you come back'],
  meeting_auto_stop: ['Stop meeting when the room is empty', 'Stops and summarizes after 3 minutes alone'],
  hold_notifications: ['Hold notifications until you are near', 'Gentle nudges wait until someone is closer than 1.5 m'],
  sleep_sound_auto_off: ['Sleep sounds off when you sleep', 'Stops after 25 minutes of stillness and logs the night'],
  break_nudger: ['Desk break nudge', 'A reminder after an hour at the desk'],
  adaptive_volume: ['Distance-adaptive voice volume', 'Quieter up close, louder across the room'],
  pet_log: ['Pet sighting log', 'Keeps the last 50 times a dog or cat was seen'],
};
const KIND_NAMES = { empty: 'Nobody', person: 'Person', dog: 'Dog', cat: 'Cat', other: 'Something else', unknown_dark: 'Unknown (dark room)' };
const SVGNS = 'http://www.w3.org/2000/svg';
function svgEl(name, attrs, text) {
  const e = document.createElementNS(SVGNS, name);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text) e.textContent = text;
  return e;
}
// A half circle, the sensor at the bottom centre. The radar knows distance only, not direction,
// so the dots sit on the middle line, the moving one a little to the left.
function drawRadarArc(r) {
  const svg = $('radar_arc'), cx = 160, cy = 168, R = 150, max = r.max_distance_cm || 300;
  const parts = [];
  for (let i = 1; i <= 4; i++) {
    const rr = R * i / 4;
    parts.push(svgEl('path', { d: `M ${cx - rr} ${cy} A ${rr} ${rr} 0 0 1 ${cx + rr} ${cy}`, fill: 'none', stroke: 'currentColor', 'stroke-opacity': 0.18, 'stroke-width': 1 }));
    parts.push(svgEl('text', { x: cx + rr - 2, y: cy - 3, 'font-size': 8, fill: 'currentColor', 'fill-opacity': 0.5, 'text-anchor': 'end' }, Math.round(max * i / 4) + ' cm'));
  }
  parts.push(svgEl('line', { x1: cx, y1: cy, x2: cx, y2: cy - R, stroke: 'currentColor', 'stroke-opacity': 0.12 }));
  parts.push(svgEl('circle', { cx, cy, r: 4, fill: 'currentColor' }));
  const dot = (t, dx, colour, label) => {
    if (!t) return;
    const rr = Math.min(R, R * t.distance_cm / max), a = (90 + dx) * Math.PI / 180;
    parts.push(svgEl('circle', { cx: cx + rr * Math.cos(a), cy: cy - rr * Math.sin(a), r: 7 + Math.min(8, t.energy / 12), fill: colour, 'fill-opacity': 0.75 }));
    parts.push(svgEl('text', { x: cx + rr * Math.cos(a), y: cy - rr * Math.sin(a) + 3, 'font-size': 8, 'text-anchor': 'middle', fill: '#fff' }, label));
  };
  dot(r.stationary, -6, '#6b7a99', 'S');
  dot(r.moving, 6, 'var(--accent)', 'M');
  if (r.present) parts.push(svgEl('text', { x: cx, y: 16, 'font-size': 13, 'text-anchor': 'middle', fill: 'currentColor' }, KIND_NAMES[r.target] || r.target));
  svg.replaceChildren(...parts);
}
const radarRows = (list, fmt) => list.map((x) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: fmt(x)[0] }), el('small', { textContent: fmt(x)[1] }))));
LOADERS.radar = async () => {
  const r = await api('/api/radar');
  $('radar_none').hidden = r.online; $('radar_arc').hidden = !r.online;
  if (r.online) drawRadarArc(r);
  $('radar_tiles').replaceChildren(
    tile('Status', !r.online ? 'No radar' : r.suspended ? 'Off (travel mode)' : r.present ? 'Someone is here' : 'Empty'),
    tile('Target', r.present ? (KIND_NAMES[r.target] || r.target) : '–'),
    tile('Distance', r.distance_cm == null ? '–' : r.distance_cm + ' cm'),
    tile('Moving', r.moving ? r.moving.distance_cm + ' cm' : '–'),
    tile('Still', r.stationary ? r.stationary.distance_cm + ' cm' : '–'),
    tile('Held notifications', String(r.held_notifications)));
  const box = $('radar_toggles');
  if (box.dataset.built !== '1') {
    box.dataset.built = '1';
    box.replaceChildren(...Object.entries(RADAR_LABELS).map(([key, [name, hint]]) => {
      const input = el('input', { type: 'checkbox', id: 'rt_' + key, ariaLabel: name });
      input.addEventListener('change', async () => { if (!await save('/api/radar', { [key]: input.checked })) input.checked = !input.checked; });
      return el('div', { className: 'row' }, el('span', { className: 'label' }, name, el('small', { textContent: hint })), el('label', { className: 'switch' }, input, el('span')));
    }));
  }
  for (const key of Object.keys(RADAR_LABELS)) if (idle('rt_' + key)) $('rt_' + key).checked = !!r.toggles[key];
  $('pet_none').hidden = r.pet_log.length > 0;
  $('pet_list').replaceChildren(...radarRows(r.pet_log, (p) => [p.kind === 'dog' ? 'Dog' : 'Cat', p.time]));
  $('sleep_none').hidden = r.sleep_log.length > 0;
  $('sleep_list').replaceChildren(...radarRows(r.sleep_log, (s) => [s.date + ': still from ' + s.still_from, s.still_minutes + ' minutes' + (s.sound ? ', ' + s.sound + ' stopped' : '')]));
};
// The arc moves, so this tab refreshes once a second while it is open.
setInterval(() => { if (!$('tab-radar').hidden) LOADERS.radar().catch(() => {}); }, 1000);

