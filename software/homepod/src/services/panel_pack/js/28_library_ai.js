// ---- Library & AI (services/web_media.rs)
PACK_TABS.push(['lib', 'Library & AI', 'system']);
const mlBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const mlItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const mlPost = (path, body, ok) => act(() => postJson(path, body || {}), ok);
const mlTry = async (path) => { try { return await api(path); } catch (e) { return null; } };
const mlLeft = (until, now) => Math.max(0, Math.ceil((until - now) / 1000));
function mlWire() {
  if (mlWire.done) return; mlWire.done = true;
  const lockPost = async (path, body, okMsg) => { try { await postJson(path, body); toast(okMsg); } catch (e) { toast(e.message, true); } refresh(); };
  $('ml_unlock').onclick = async () => { const pin = $('ml_pin').value; $('ml_pin').value = ''; await lockPost('/api/lock/unlock', { pin }, 'Unlocked'); };
  $('ml_pin').onkeydown = (e) => { if (e.key === 'Enter') $('ml_unlock').click(); };
  $('ml_lock_now').onclick = () => lockPost('/api/lock/lock', {}, 'Locked');
  $('ml_guest_on').onclick = () => lockPost('/api/lock/guest', { on: true }, 'Guest mode on');
  $('ml_guest_off').onclick = () => lockPost('/api/lock/guest', { on: false }, 'Guest mode off');
  const setPin = async (nw) => { const old = $('ml_old_pin').value; $('ml_old_pin').value = ''; $('ml_new_pin').value = ''; await lockPost('/api/lock/pin', { old, new: nw }, nw ? 'PIN saved' : 'PIN removed'); };
  $('ml_set_pin').onclick = () => setPin($('ml_new_pin').value);
  $('ml_clear_pin').onclick = () => confirm('Remove the PIN? Nothing will be locked.') && setPin('');
  $('ml_save_opts').onclick = () => {
    const areas = [...document.querySelectorAll('#ml_areas input:checked')].map((b) => b.value);
    lockPost('/api/lock/options', { areas, auto_lock_minutes: Number($('ml_auto').value) || 0, face_unlock: $('ml_face').checked, lock_on_unknown_face: $('ml_unknown').checked,
      face_names: $('ml_names').value.split(',').map((s) => s.trim()).filter(Boolean) }, 'Saved');
  };
  $('ml_pl_pin').onclick = async () => { const u = $('ml_pl_url').value.trim(); if (u && await mlPost('/api/music/library/pin', { playlist: u }, 'Reading the playlist')) $('ml_pl_url').value = ''; };
  $('ml_play').onclick = () => mlPost('/api/music/library/play', {}, (r) => r.message || 'Playing');
  $('ml_sync').onclick = () => mlPost('/api/music/library/sync', {}, 'Sync started');
  $('ml_retry').onclick = () => mlPost('/api/music/library/retry', {}, 'Trying again');
  $('ml_cancel').onclick = () => mlPost('/api/music/library/cancel', {}, 'Queue cleared');
  $('ml_lang').onchange = () => mlPost('/api/summary-language', { language: $('ml_lang').value }, 'Saved');
  for (const r of document.querySelectorAll('input[name=ml_ai]')) r.onchange = () => mlPost('/api/offline-ai/mode', { mode: r.value }, 'Saved');
  $('ml_ai_dl').onclick = () => mlPost('/api/offline-ai/download', {}, 'Download started');
  $('ml_ai_cancel').onclick = () => mlPost('/api/offline-ai/cancel', {}, 'Cancelled (it can be resumed)');
  $('ml_ai_del').onclick = () => confirm('Delete the downloaded model?') && mlPost('/api/offline-ai/delete', { mode: document.querySelector('input[name=ml_ai]:checked')?.value }, 'Deleted');
  $('ml_pc_go').onclick = async () => {
    $('ml_pc_go').disabled = true; $('ml_pc_a').textContent = 'Looking...';
    try { const r = await postJson('/api/pcscreen/ask', { question: $('ml_pc_q').value }); $('ml_pc_a').textContent = r.text; }
    catch (e) { $('ml_pc_a').textContent = ''; toast(e.message, true); }
    $('ml_pc_go').disabled = false;
  };
}
LOADERS.lib = async () => {
  mlWire();
  const [lk, lib, sl, ai] = await Promise.all(['/api/lock', '/api/music/library', '/api/summary-language', '/api/offline-ai'].map(mlTry));
  if (lk) {
    const left = mlLeft(lk.lockout_until, lk.now);
    $('ml_lock_state').textContent = !lk.has_pin ? 'No PIN is set, so nothing is locked. Set a 4-digit PIN below.' : left > 0 ? 'Locked. The PIN pad is blocked for ' + left + ' seconds.' : lk.locked ? 'Locked: ' + lk.areas.join(', ') + ' are closed.' : 'Open.' + (lk.guest ? ' Guest mode.' : '');
    $('ml_lock_unlock_row').hidden = !lk.locked;
    $('ml_lock_now').disabled = !lk.has_pin || lk.locked;
    $('ml_old_pin').hidden = !(lk.has_pin && lk.locked);
    $('ml_clear_pin').hidden = !lk.has_pin;
    if (!$('tab-lib').contains(document.activeElement) || document.activeElement === document.body) {
      if (!$('ml_areas').children.length) $('ml_areas').replaceChildren(...lk.all_areas.map((a) => el('label', {}, el('input', { type: 'checkbox', value: a }), ' ' + a.replace('_', ' '))));
      for (const b of $('ml_areas').querySelectorAll('input')) b.checked = lk.areas.includes(b.value);
      $('ml_auto').value = lk.auto_lock_minutes; $('ml_face').checked = lk.face_unlock; $('ml_unknown').checked = lk.lock_on_unknown_face; $('ml_names').value = lk.face_names.join(', ');
    }
  }
  if (lib) {
    const i = lib.info;
    $('ml_lib_state').textContent = i.tracks + ' songs (' + i.pinned + ' pinned), ' + mb(i.bytes) + (i.budget_bytes ? ' of ' + mb(i.budget_bytes) + ' budget' : ', no size limit') + ', ' + mb(i.free_bytes) + ' free. Folder: ' + i.dir;
    $('ml_lib_bar').style.setProperty('--p', i.budget_bytes ? Math.min(1, i.bytes / i.budget_bytes) : 0);
    $('ml_lib_dl').textContent = i.downloading ? 'Saving: ' + i.downloading + (i.progress ? ' ' + Math.round(i.progress * 100) + '%' : '') + (i.queued ? ', ' + i.queued + ' waiting' : '') : (i.queued ? i.queued + ' waiting' : '') + (i.failed ? ' ' + i.failed + ' failed' : '');
    $('ml_server').textContent = i.server_kind ? 'Music server (' + i.server_kind + '): ' + i.server + (i.last_sync ? '. Last sync ' + i.last_sync : '') : 'No music server is set. Add [music_server] to config.toml (kind subsonic or rsync) and MUSIC_SERVER_PASSWORD to secrets.toml.';
    $('ml_sync').disabled = !i.server_kind;
    $('ml_q_none').hidden = lib.queue.length > 0;
    $('ml_q_list').replaceChildren(...lib.queue.map((q) => mlItem(q.title, q.state + (q.pin ? ', pinned' : '') + (q.bytes_total ? ' ' + Math.round(100 * q.bytes_done / q.bytes_total) + '%' : '') + (q.tries ? ', try ' + q.tries : '') + (q.error ? ': ' + q.error : ''))));
    $('ml_pls').replaceChildren(...lib.playlists.map((u) => mlItem(u, 'pinned playlist', mlBtn('Unpin', () => mlPost('/api/music/library/unpin', { playlist: u }, 'Unpinned')))));
    $('ml_t_none').hidden = lib.tracks.length > 0;
    $('ml_t_list').replaceChildren(...lib.tracks.map((t) => mlItem(t.title, (t.artist ? t.artist + ' - ' : '') + mb(t.bytes) + (t.pinned ? ', pinned' : ''),
      mlBtn(t.pinned ? 'Unpin' : 'Pin', () => t.pinned ? mlPost('/api/music/library/unpin', { id: t.id }, 'Unpinned') : mlPost('/api/music/library/pin', t, 'Pinned')),
      mlBtn('Remove', () => confirm('Remove this song from the device?') && mlPost('/api/music/library/remove', { id: t.id }, 'Removed')))));
  }
  if (sl && idle('ml_lang')) $('ml_lang').value = sl.default;
  if (ai) {
    const cur = ai.current;
    for (const r of document.querySelectorAll('input[name=ml_ai]')) if (idle(r.id || 'ml_ai_dl')) r.checked = r.value === cur.mode;
    $('ml_ai_state').textContent = cur.mode === 'off' ? 'Off. Nothing is loaded and no memory is used.' : cur.model + ': ' + (cur.downloaded ? 'downloaded' : 'not downloaded, ' + cur.size_text) + (cur.loaded ? ', running now' : ', not loaded') + '. About ' + cur.ram_mb + ' MB of memory while running. ' + mb(cur.free_bytes) + ' free.';
    $('ml_ai_bar').style.setProperty('--p', Math.round(100 * cur.progress) / 100);
    $('ml_ai_dl').disabled = cur.mode === 'off' || cur.downloaded || cur.downloading;
    $('ml_ai_cancel').disabled = !cur.downloading; $('ml_ai_del').disabled = !cur.downloaded;
    $('ml_ai_note').textContent = (cur.error ? cur.error + '. ' : '') + (cur.llama_server_found ? '' : 'llama-server (llama.cpp) is not installed on this device. ') + (cur.mode !== 'off' && !cur.downloaded ? 'Checking the exact size...' : '');
    if (cur.mode !== 'off' && !cur.downloaded && !cur.size_exact) mlTry('/api/offline-ai/size?mode=' + cur.mode).then((r) => { if (r && r.exact) $('ml_ai_state').textContent = cur.model + ': not downloaded, ' + r.size_text + '. About ' + cur.ram_mb + ' MB of memory while running.'; $('ml_ai_note').textContent = (cur.llama_server_found ? '' : 'llama-server (llama.cpp) is not installed on this device. '); });
  }
};
setInterval(() => { if (!$('tab-lib').hidden) LOADERS.lib().catch(() => {}); }, 2000);

