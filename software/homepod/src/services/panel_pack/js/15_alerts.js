// ---- Alerts: Away Mode log
let alertKey = '';
$('alerts_clear').addEventListener('click', () => act(() => del('/api/alerts'), 'Log cleared'));
LOADERS.alerts = async () => {
  const a = await api('/api/alerts');
  $('away_state').textContent = a.away_mode ? 'Away Mode is on.' : 'Away Mode is off.';
  $('alerts_none').hidden = a.alerts.length > 0;
  const key = JSON.stringify(a.alerts);
  if (key === alertKey) return;
  alertKey = key;
  $('alert_list').replaceChildren(...a.alerts.map((x) => el('div', { className: 'item' },
    el('span', {}, el('b', { textContent: x.label }), el('small', { textContent: ' ' + x.time + ' · ' + Math.round(x.confidence * 100) + '% sure' })),
    x.photo ? el('a', { href: '/api/alerts/photo?file=' + x.photo, target: '_blank' }, el('img', { src: '/api/alerts/photo?file=' + x.photo, alt: 'Camera picture', loading: 'lazy', style: 'height:64px;border-radius:8px' })) : el('small', { textContent: 'No picture' }))));
};

