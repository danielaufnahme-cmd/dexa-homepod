// ===== Feature pack: extra tabs. Each tab registers a loader in LOADERS. =====
const PACK_TABS = [['meetings', 'Summarized', 'wallpapers'], ['clock', 'Clock & Frame', 'wallpapers'], ['music', 'Music', 'wallpapers'], ['camera', 'Camera', 'wallpapers'], ['voice', 'Voice', 'wallpapers'], ['parcels', 'Deliveries', 'system'], ['travel', 'Travel', 'system'], ['study', 'Study & Flashcards', 'system'], ['backup', 'Backup', 'system'], ['alerts', 'Alerts', 'system'], ['power', 'Power', 'system'], ['radar', 'Radar', 'system'], ['diag', 'Hardware', 'system'], ['health', 'Health', 'system'], ['net', 'Network', 'system'], ['msg', 'Messages & PC', 'system'], ['slides', 'Slides', 'system']];
const tile = (k, v) => el('div', { className: 'tile' }, el('small', { textContent: k }), el('b', { textContent: v }));
const mb = (bytes) => bytes >= 1e9 ? (bytes / 1e9).toFixed(1) + ' GB' : Math.round(bytes / 1e6) + ' MB';
const del = (path) => api(path, { method: 'DELETE' });
async function act(fn, okMsg) {
  try { const r = await fn(); if (okMsg) toast(typeof okMsg === 'function' ? okMsg(r) : okMsg); refresh(); return r; }
  catch (e) { toast(e.message, true); }
}

// ---- preferences (shared by several tabs)
let prefs = {};
async function loadPrefs() {
  prefs = await api('/api/prefs');
  for (const box of document.querySelectorAll('input[id^="pref_"][type=checkbox]')) if (idle(box.id)) box.checked = !!prefs[box.id.slice(5)];
  for (const sel of document.querySelectorAll('select[id^="pref_"]')) if (idle(sel.id)) sel.value = prefs[sel.id.slice(5)];
}
function wirePrefs() {
  for (const box of document.querySelectorAll('input[id^="pref_"][type=checkbox]')) {
    box.addEventListener('change', async () => { if (!await save('/api/prefs', { [box.id.slice(5)]: box.checked })) box.checked = !box.checked; });
  }
  for (const sel of document.querySelectorAll('select[id^="pref_"]')) sel.addEventListener('change', () => save('/api/prefs', { [sel.id.slice(5)]: sel.value }));
}

