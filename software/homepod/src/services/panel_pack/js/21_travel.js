// ---- Travel board
const TS_NUM = ['flight_buffer_min', 'train_buffer_min', 'trip_buffer_min', 'travel_min', 'rush_hour_extra_pct', 'heads_up_min'];
let trKey = '';
$('tr_add').addEventListener('click', async () => {
  const body = { kind: $('tr_kind').value, code: $('tr_code').value, destination: $('tr_dest').value, origin: $('tr_origin').value, depart: $('tr_depart').value };
  if (await act(() => postJson('/api/travel', body), 'Trip added')) { for (const id of ['tr_code', 'tr_dest', 'tr_origin', 'tr_depart']) $(id).value = ''; trKey = ''; }
});
$('ts_save').addEventListener('click', () => {
  const settings = { speak: $('ts_speak').checked };
  for (const k of TS_NUM) settings[k] = Math.max(0, parseInt($('ts_' + k).value, 10) || 0);
  act(() => postJson('/api/travel', { settings }), 'Travel settings saved');
});
LOADERS.travel = async () => {
  const d = await api('/api/travel');
  for (const k of TS_NUM) if (idle('ts_' + k)) $('ts_' + k).value = d.settings[k];
  if (idle('ts_speak')) $('ts_speak').checked = !!d.settings.speak;
  $('tr_none').hidden = d.trips.length > 0;
  if (document.activeElement && $('tr_list').contains(document.activeElement)) return;
  const key = JSON.stringify(d.trips);
  if (key === trKey) return;
  trKey = key;
  $('tr_list').replaceChildren(...d.trips.map((t) => {
    const delay = fieldIn(String(t.delay_min), '0', 'Delay in minutes', { type: 'number', style: 'width:5em' });
    const gate = fieldIn(t.gate, 'Gate', 'Gate', { style: 'width:5em' });
    const plat = fieldIn(t.platform, 'Platform', 'Platform', { style: 'width:6em' });
    const saveBtn = el('button', { className: 'btn', type: 'button', textContent: 'Save',
      onclick: () => act(() => postJson('/api/travel', { id: t.id, delay_min: parseInt(delay.value, 10) || 0, gate: gate.value, platform: plat.value }), 'Trip updated') });
    const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove' });
    tapTwice(rm, 'Remove', () => act(() => del('/api/travel?id=' + t.id), 'Trip removed'));
    const where = [t.origin, t.destination].filter(Boolean).join(' → ');
    const spots = [t.terminal && 'Terminal ' + t.terminal, t.gate && 'Gate ' + t.gate, t.platform && 'Platform ' + t.platform].filter(Boolean).join(' · ');
    return el('div', { className: 'item' },
      el('span', {}, el('b', { textContent: t.code || t.title }), el('small', { textContent: ' ' + where }), el('br'),
        el('small', { textContent: clock(t.depart) + (spots ? ' · ' + spots : '') + ' · ' + t.status + ' · ' + t.countdown })),
      el('span', { className: 'actions' }, el('small', { textContent: 'Delay' }), delay, gate, plat, saveBtn, rm));
  }));
};

