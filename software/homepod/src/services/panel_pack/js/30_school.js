// ---- School & Learning: school mode, Carry Modes, class recorder, Study Hub
PACK_TABS.push(['school', 'School', 'system']);
const scBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const scItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const scPost = (path, body, ok) => act(() => postJson(path, body || {}), ok);
const scOnOff = (v) => v ? 'on' : 'off';
// Carry controls: switch id -> [action, CarryView field]
const SC_CARRY = { sc_pretrip: ['pretrip', 'pretrip_charge'], sc_usb: ['usb', 'usb_on'], sc_sun: ['sun_boost', 'sun_boost'], sc_offline: ['offline_first', 'offline_first'],
  sc_sao: ['screen_off_audio', 'screen_off_audio'], sc_hotel: ['hotel_router', 'hotel_router'], sc_priv: ['privacy_lock', 'privacy_lock'], sc_keepwifi: ['keep_wifi', 'keep_wifi'] };
let scNote = null;
let scHubTimer = 0;
// Notes, transcripts and model answers are untrusted: only textContent, never HTML.
function scMarkdown(md) {
  const out = [];
  for (const raw of String(md).split('\n')) {
    const line = raw.trimEnd();
    const h = /^(#{1,4})\s+(.*)$/.exec(line);
    if (h) out.push(el('h3', { textContent: h[2] }));
    else if (/^\s*[-*]\s+/.test(line)) out.push(el('div', { textContent: '• ' + line.replace(/^\s*[-*]\s+/, '') }));
    else if (line.trim()) out.push(el('div', { textContent: line }));
  }
  return out;
}
function scRenderHub(h) {
  $('sc_hub_title').textContent = h.open ? (h.title || '') + (h.subtitle ? ' · ' + h.subtitle : '') : '';
  $('sc_hub_blocks').replaceChildren(...(h.open ? h.blocks : []).map((b) => el('p', { textContent: b.text, title: b.kind })));
  $('sc_hub_chips').replaceChildren(...(h.open ? h.chips : []).map((c) => el('button', { className: 'chip', type: 'button', textContent: c.label, onclick: () => scHubChip(c.id) })));
  $('sc_hub_actions').hidden = !h.open;
  $('sc_hub_in').hidden = $('sc_hub_send').hidden = !(h.open && h.input);
  if (h.open && h.input) $('sc_hub_in').placeholder = h.input_hint || 'Your answer';
}
async function scHubInput() {
  const text = $('sc_hub_in').value.trim();
  if (text && await scPost('/api/study/hub/input', { text })) { $('sc_hub_in').value = ''; setTimeout(() => scHubPoll(), 400); }
}
async function scHubOpen(tool) { if (await scPost('/api/study/hub/open', { tool, arg: '' })) setTimeout(() => scHubPoll(), 400); }
async function scHubPoll(tries = 40) {
  clearTimeout(scHubTimer);
  let h;
  try { h = await api('/api/study/hub'); } catch (e) { return; }
  scRenderHub(h);
  if (h.busy && tries > 0) scHubTimer = setTimeout(() => scHubPoll(tries - 1), 1000);
}
async function scHubChip(id) { if (await scPost('/api/study/hub/chip', { id })) { setTimeout(() => scHubPoll(), 400); } }
async function scAsk() {
  const text = $('sc_ask').value.trim();
  if (!text) return;
  if (await scPost('/api/study/ask', { text })) { $('sc_ask').value = ''; $('sc_hub_title').textContent = 'Thinking…'; setTimeout(() => scHubPoll(), 500); }
}
async function scOpenNote(path) {
  let d;
  try { d = await api('/api/study/note?path=' + encodeURIComponent(path)); } catch (e) { return toast(e.message, true); }
  scNote = path;
  $('sc_note_title').textContent = path;
  $('sc_note_body').replaceChildren(...scMarkdown(d.markdown));
  $('sc_note_view').hidden = false;
}
async function scSearch() {
  const q = $('sc_q').value.trim();
  if (!q) return;
  let r;
  try { r = await api('/api/study/search?q=' + encodeURIComponent(q)); } catch (e) { return toast(e.message, true); }
  $('sc_q_none').hidden = r.hits.length > 0;
  $('sc_q_hits').replaceChildren(...r.hits.map((h) => scItem(h.note.subject + ' · ' + h.note.topic, h.snippet, scBtn('Open', () => scOpenNote(h.note.path)))));
}
function scWire() {
  if (scWire.done) return; scWire.done = true;
  const sw = (id, fn) => $(id).addEventListener('change', async () => { if (!await fn($(id).checked)) $(id).checked = !$(id).checked; });
  sw('sc_mode', (on) => save('/api/school/mode', { on }, on ? 'School mode on' : 'School mode off'));
  sw('sc_sound', (on) => save('/api/school/sound', { on }, on ? 'Sound allowed at school' : 'Muted at school'));
  sw('sc_carry_school', (on) => save('/api/carry/mode', { mode: on ? 'school' : 'off' }, on ? 'School Carry Mode on' : 'Carry mode off'));
  sw('sc_carry_carry', (on) => save('/api/carry/mode', { mode: on ? 'carry' : 'off' }, on ? 'Carry Mode on' : 'Carry mode off'));
  for (const [id, [action]] of Object.entries(SC_CARRY)) sw(id, (on) => save('/api/carry/action', { action, value: scOnOff(on) }));
  $('sc_rec').onclick = () => scPost('/api/lecture/toggle', { subject: $('sc_subject').value.trim() });
  $('sc_confused').onclick = () => scPost('/api/lecture/confused', {}, 'Marked');
  $('sc_note_close').onclick = () => { scNote = null; $('sc_note_view').hidden = true; };
  $('sc_ask_go').onclick = scAsk;
  $('sc_ask').onkeydown = (e) => { if (e.key === 'Enter') scAsk(); };
  $('sc_hub_close').onclick = async () => { if (await scPost('/api/study/hub/close', {})) setTimeout(() => scHubPoll(0), 300); };
  $('sc_hub_send').onclick = scHubInput;
  $('sc_hub_in').onkeydown = (e) => { if (e.key === 'Enter') scHubInput(); };
  $('sc_q_go').onclick = scSearch;
  $('sc_q').onkeydown = (e) => { if (e.key === 'Enter') scSearch(); };
}
function scPlanText(p) {
  const bits = ['CPU ' + p.cpu.toLowerCase() + ' on ' + p.cores + ' cores', p.refresh_hz + ' Hz screen'];
  bits.push(p.brightness ? 'brightness ' + p.brightness[0] + '–' + p.brightness[1] + '%' : 'brightness as set');
  bits.push('camera ' + p.camera.toLowerCase(), 'Wi-Fi ' + p.wifi.toLowerCase(), 'USB ' + (p.usb_power ? 'powered' : 'off'));
  if (p.frozen) bits.push('background jobs paused');
  return bits.join(' · ');
}
LOADERS.school = async () => {
  scWire();
  const s = await api('/api/school');
  const sc = s.school, c = s.carry, l = s.lecture;
  if (idle('sc_mode')) $('sc_mode').checked = sc.school_mode;
  if (idle('sc_sound')) $('sc_sound').checked = sc.allow_sound;
  $('sc_mode_note').textContent = sc.school_mode ? (sc.scheduled && !sc.manual ? 'On by the schedule' : 'On') : 'Off';
  $('sc_muted').textContent = sc.audio_muted ? 'Muted now' : 'Sound is allowed now';
  if (idle('sc_carry_school')) $('sc_carry_school').checked = c.mode === 'school';
  if (idle('sc_carry_carry')) $('sc_carry_carry').checked = c.mode === 'carry';
  const live = c.mode === 'school' || c.mode === 'carry';
  $('sc_carry_live').hidden = !live;
  if (live) {
    $('sc_tiles').replaceChildren(tile('Battery', Math.round(c.battery_pct) + '%'), tile(c.on_battery ? 'Time left' : 'Power', c.on_battery ? (c.runtime_label || '–') : 'Plugged in'),
      tile('Draw', c.draw_w.toFixed(1) + ' W'), tile('Temperature', Math.round(c.temp_c) + ' °C' + (c.thermal_warn ? ' (hot)' : '')),
      tile('Power bank', c.usb_on ? c.usb_watts.toFixed(1) + ' W' : 'Off'));
    for (const [id, [, field]] of Object.entries(SC_CARRY)) if (idle(id)) $(id).checked = !!c[field];
    $('sc_pretrip_note').textContent = 'Charges to ' + c.charge_limit_pct + '%';
    $('sc_usb_note').textContent = c.usb_cut ? 'Cut: battery is low' : (c.usb_on ? 'Phone charging' : '');
    $('sc_hotel_note').textContent = c.hotel_router ? 'Sharing' + (c.tethered ? ' · phone tethered' : '') : (c.captive_url ? 'Sign-in page found' : '');
    $('sc_carry_note').textContent = c.note || '';
  }
  const p = s.power;
  $('sc_plan_none').hidden = !!p; $('sc_plan').textContent = p ? scPlanText(p) : '';
  $('sc_rec').textContent = l.recording ? 'Stop recording' : 'Start recording';
  $('sc_rec').classList.toggle('primary', !l.recording);
  $('sc_confused').disabled = !l.recording;
  if (idle('sc_subject') && l.recording) $('sc_subject').value = l.subject;
  const min = Math.floor(l.elapsed_s / 60), sec = String(l.elapsed_s % 60).padStart(2, '0');
  $('sc_rec_state').textContent = l.recording ? 'Recording ' + l.subject + ' · ' + min + ':' + sec + ' · ' + l.markers + ' marked'
    : l.processing ? 'Writing the note… ' + l.chunks_done + ' of ' + l.chunks_total : 'Not recording.';
  let st;
  try { st = await api('/api/study'); } catch (e) { return; } // locked or no notes
  const o = st.overview;
  $('sc_tiles_hub').replaceChildren(...st.tiles.map((t) => el('button', { className: 'chip', type: 'button', textContent: t.label, title: t.hint, onclick: () => scHubOpen(t.id) })));
  $('sc_bundles_none').hidden = o.bundles.length > 0;
  $('sc_bundles').replaceChildren(...o.bundles.map((b) => scItem(b.title + ' · ' + b.subject, b.date + ' · ' + b.days_left + ' days · ' + b.lectures + ' lectures' + (b.label ? ' · ' + b.label : ''))));
  $('sc_props_none').hidden = o.proposals.length > 0;
  $('sc_props').replaceChildren(...o.proposals.map((q) => scItem(q.title, q.kind + ' · ' + q.date + (q.subject ? ' · ' + q.subject : ''),
    scBtn('Add', () => scPost('/api/lecture/calendar', { id: q.id, add: true }, 'Added to the calendar'), false), scBtn('Dismiss', () => scPost('/api/lecture/calendar', { id: q.id, add: false }, 'Dismissed')))));
  $('sc_notes_none').hidden = o.notes.length > 0;
  $('sc_notes').replaceChildren(...o.notes.map((n) => scItem(n.subject + ' · ' + n.topic, n.date + (n.exam_hints ? ' · ' + n.exam_hints + ' exam hints' : ''), scBtn('Open', () => scOpenNote(n.path)))));
};
setInterval(() => { if (!$('tab-school').hidden && $('sc_rec_state').textContent.startsWith('Recording')) LOADERS.school().catch(() => {}); }, 1000);

