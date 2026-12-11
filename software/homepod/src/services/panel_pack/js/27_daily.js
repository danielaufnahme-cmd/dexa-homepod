// ---- Daily helpers (services/web_daily.rs)
PACK_TABS.push(['daily', 'Daily', 'system']);
const dyRows = (list, build) => list.map(build);
const dyBtn = (text, fn, quiet = true) => el('button', { className: 'btn' + (quiet ? ' quiet' : ''), type: 'button', textContent: text, onclick: fn });
const dyItem = (title, sub, ...buttons) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: title }), el('small', { textContent: sub })), ...buttons);
const dyPost = (path, body, ok) => act(() => postJson(path, body), ok);
function dyWire() {
  if (dyWire.done) return; dyWire.done = true;
  $('dy_drop_go').onclick = async () => { const t = $('dy_drop_text').value.trim(); if (t && await dyPost('/api/drop', { text: t }, 'Shown on the screen')) $('dy_drop_text').value = ''; };
  $('dy_note_go').onclick = async () => { const t = $('dy_note_text').value.trim(); if (t && await dyPost('/api/voicenotes', { kind: $('dy_note_kind').value, text: t }, (r) => r.delivered ? 'Sent to the PC inbox' : 'Saved, waiting for the PC')) $('dy_note_text').value = ''; };
  $('dy_rc_go').onclick = async () => { $('dy_rc_go').disabled = true; toast('Reading the receipt…'); await dyPost('/api/receipts/capture', {}, (r) => r.message || 'Saved'); $('dy_rc_go').disabled = false; };
  $('dy_guest_show').onclick = () => dyPost('/api/guestwifi/show', {}, 'Shown on the HomePod');
  $('dy_bd_add').onclick = async () => {
    const name = $('dy_bd_name').value.trim(), d = $('dy_bd_date').value; if (!name || !d) { toast('Name and date please', true); return; }
    const [y, m, day] = d.split('-').map(Number);
    if (await dyPost('/api/birthdays', { name, month: m, day, year: $('dy_bd_year').checked ? y : null, check_in_days: Number($('dy_bd_check').value) || 0 }, 'Saved')) { $('dy_bd_name').value = ''; $('dy_bd_date').value = ''; $('dy_bd_check').value = ''; }
  };
  $('dy_call').onchange = () => dyPost('/api/callsign', { on: $('dy_call').checked }, null);
  $('dy_call_rec').onclick = () => dyPost('/api/callsign/record', {}, 'Meeting recorder started');
  $('dy_wi_add').onclick = async () => {
    const item = $('dy_wi_item').value.trim(), place = $('dy_wi_place').value.trim(); if (!item || !place) return;
    if (await dyPost('/api/whereis', { item, place, photo: $('dy_wi_photo').checked }, 'Remembered')) { $('dy_wi_item').value = ''; $('dy_wi_place').value = ''; }
  };
  const ask = async (show) => {
    const q = $('dy_q_text').value.trim(); if (!q) return;
    try { const r = show ? await postJson('/api/quick', { q }) : await api('/api/quick?q=' + encodeURIComponent(q)); $('dy_q_out').textContent = r.title + ': ' + r.lines.join(' | '); }
    catch (e) { $('dy_q_out').textContent = e.message; }
  };
  $('dy_q_go').onclick = () => ask(false); $('dy_q_show').onclick = () => ask(true);
  $('dy_q_text').addEventListener('keydown', (e) => { if (e.key === 'Enter') ask(false); });
  $('dy_news_go').onclick = async () => { $('dy_news_go').disabled = true; toast('Fetching the news…'); await act(() => postJson('/api/news/refresh', {}), 'Digest ready'); $('dy_news_go').disabled = false; };
}
LOADERS.daily = async () => {
  dyWire();
  const [drops, notes, rc, gw, bd, call, wi, news, aw, vn] = await Promise.all([
    api('/api/drop'), api('/api/voicenotes'), api('/api/receipts'), api('/api/guestwifi'),
    api('/api/birthdays'), api('/api/callsign'), api('/api/whereis'), api('/api/news'), api('/api/alarm-wake'), api('/api/voice-night'),
  ]);
  $('dy_drop_none').hidden = drops.drops.length > 0;
  const last = drops.drops[0]; $('dy_drop_qr').hidden = !last; if (last) $('dy_drop_qr').src = '/api/drop/qr.png?id=' + last.id;
  $('dy_drop_list').replaceChildren(...dyRows(drops.drops, (d) => dyItem(d.text.slice(0, 120), d.time + ' - ' + d.kind, el('a', { className: 'btn quiet', textContent: 'QR', href: '/api/drop/qr.png?id=' + d.id, target: '_blank' }))));
  $('dy_clip_none').hidden = drops.clipboard.length > 0;
  $('dy_clip_list').replaceChildren(...dyRows(drops.clipboard.slice(0, 20), (c, i) => dyItem(c.slice(0, 120), '#' + i,
    dyBtn('Send back', () => dyPost('/api/clipboard/send', { index: i }, 'Sent to the PC')), el('a', { className: 'btn quiet', textContent: 'QR', href: '/api/clipboard/qr.png?index=' + i, target: '_blank' }))));
  $('dy_note_state').textContent = !notes.link_on ? 'The PC link is off: notes wait here (' + notes.waiting + ' waiting).' : notes.pc_connected ? 'PC connected. ' + notes.waiting + ' waiting, ' + notes.delivered + ' delivered.' : 'PC not connected: ' + notes.waiting + ' waiting, sent when it is back.';
  $('dy_rc_none').hidden = rc.items.length > 0;
  $('dy_rc_list').replaceChildren(...dyRows(rc.items, (r) => dyItem(r.item + (r.store ? ' - ' + r.store : ''),
    r.purchase_date + (r.price != null ? ', ' + r.price + ' ' + r.currency : '') + '; ' + (r.warranty_end ? 'warranty until ' + r.warranty_end + (r.days_left < 0 ? ' (over)' : ' (' + r.days_left + ' days)') : 'no warranty saved'),
    r.has_image ? el('a', { className: 'btn quiet', textContent: 'Picture', href: '/api/receipts/image?id=' + r.id, target: '_blank' }) : '',
    dyBtn('Edit', async () => {
      const item = prompt('Item', r.item); if (item === null) return;
      const date = prompt('Purchase date (YYYY-MM-DD)', r.purchase_date); if (date === null) return;
      const months = prompt('Warranty months (0 = none)', r.warranty_months); if (months === null) return;
      await dyPost('/api/receipts/update', { id: r.id, item, purchase_date: date, warranty_months: Number(months) }, 'Saved');
    }), dyBtn('Delete', () => confirm('Delete this receipt? Its picture is moved to receipts/deleted.') && act(() => del('/api/receipts?id=' + r.id), 'Deleted')))));
  $('dy_guest_state').textContent = gw.configured ? 'Network ' + gw.ssid + (gw.security === 'nopass' ? ' (open)' : ', password ' + gw.password) : 'Not set up: add [guest_wifi] ssid, password and security to config.toml.';
  $('dy_guest_qr').hidden = !gw.configured; if (gw.configured && !$('dy_guest_qr').src) $('dy_guest_qr').src = '/api/guestwifi/qr.png';
  $('dy_guest_show').disabled = !gw.configured;
  $('dy_bd_none').hidden = bd.people.length > 0;
  $('dy_bd_list').replaceChildren(...dyRows(bd.people, (p) => dyItem(p.text, p.check_in_days ? 'check in every ' + p.check_in_days + ' days' + (p.last_contact ? ', last talked ' + p.last_contact : '') : 'no check-ins',
    dyBtn('Talked today', () => dyPost('/api/birthdays/contact', { id: p.id }, 'Noted')), dyBtn('Delete', () => confirm('Delete ' + p.name + '?') && act(() => del('/api/birthdays?id=' + p.id), 'Deleted')))));
  if (idle('dy_call')) $('dy_call').checked = call.on;
  $('dy_call_rec').disabled = call.recording_meeting;
  $('dy_call_note').textContent = call.on ? 'The sign is on (' + call.source + '). Plain notifications wait; music and alerts still work.' : 'The sign is off. The PC cannot switch it yet: only voice, this panel and the screen can.';
  $('dy_wi_none').hidden = wi.items.length > 0;
  $('dy_wi_list').replaceChildren(...dyRows(wi.items, (p) => dyItem(p.item + ': ' + p.place, p.time,
    p.has_photo ? el('a', { className: 'btn quiet', textContent: 'Picture', href: '/api/whereis/photo?id=' + p.id, target: '_blank' }) : '', dyBtn('Forget', () => act(() => del('/api/whereis?id=' + p.id), 'Forgotten')))));
  $('dy_news_state').textContent = news.digest ? 'Made ' + news.made + (news.written_by_claude ? '' : ' (headlines only: no Claude key)') + '. Kept ' + news.cache_minutes + ' minutes by voice requests.' : 'No digest yet. Ask "give me the news" or press Refresh.';
  $('dy_news_text').textContent = news.digest || '';
  $('dy_news_topics').textContent = 'Topics: ' + news.topics.join(', ') + '. Feeds are set under [news] in config.toml.';
  $('dy_aw_none').hidden = aw.alarms.length > 0;
  if (!$('dy_aw_list').contains(document.activeElement)) $('dy_aw_list').replaceChildren(...dyRows(aw.alarms, (a) => {
    const mins = el('input', { type: 'number', min: 0, max: 60, value: a.sunrise_minutes, ariaLabel: 'Sunrise minutes' }); mins.style.width = '70px';
    const gentle = el('input', { type: 'checkbox', checked: a.gentle_ramp, ariaLabel: 'Gentle alarm' });
    const saveIt = () => dyPost('/api/alarm-wake', { id: a.id, sunrise_minutes: Number(mins.value) || 0, gentle_ramp: gentle.checked }, 'Saved');
    mins.onchange = saveIt; gentle.onchange = saveIt;
    return el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: a.time + (a.label ? ' ' + a.label : '') }), el('small', { textContent: a.enabled ? 'on' : 'off' })),
      el('label', {}, 'Sunrise min ', mins), el('label', {}, ' Gentle ', gentle));
  }));
  $('dy_vn_state').textContent = !vn.enabled ? 'Off.' : 'On from ' + vn.start_hour + ':00 to ' + vn.end_hour + ':00' + (vn.when_dark ? ' and when the room is dark' : '') + '. Right now: ' + (vn.soft_now ? 'soft' : 'normal') + '.';
};

