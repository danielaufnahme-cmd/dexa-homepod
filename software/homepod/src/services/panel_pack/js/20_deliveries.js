// ---- Deliveries
const PK_STATUS = [['ordered', 'Ordered'], ['shipped', 'Shipped'], ['in_transit', 'In Transit'], ['out_for_delivery', 'Out for Delivery Today'], ['delivered', 'Delivered'], ['exception', 'Delivery Problem'], ['unknown', 'Tracking']];
const pkSnake = (t) => (PK_STATUS.find(([, name]) => name === t) || ['unknown'])[0];
let pkKey = '';
$('pk_add').addEventListener('click', async () => {
  const body = { tracking: $('pk_tracking').value, carrier: $('pk_carrier').value, label: $('pk_label').value };
  if (await act(() => postJson('/api/packages', body), 'Parcel added')) { for (const id of ['pk_tracking', 'pk_carrier', 'pk_label']) $(id).value = ''; pkKey = ''; }
});
LOADERS.parcels = async () => {
  const d = await api('/api/packages');
  $('pk_headline').textContent = d.headline;
  $('pk_none').hidden = d.packages.length > 0;
  const key = JSON.stringify(d);
  if (key === pkKey) return;
  pkKey = key;
  $('pk_list').replaceChildren(...d.packages.map((p) => {
    const sel = el('select', { ariaLabel: 'Status of ' + p.label }, ...PK_STATUS.map(([v, name]) => el('option', { value: v, textContent: name })));
    sel.value = pkSnake(p.status_text);
    sel.addEventListener('change', () => act(() => postJson('/api/packages', { id: p.id, status: sel.value }), 'Status changed'));
    const rm = el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove' });
    tapTwice(rm, 'Remove', () => act(() => del('/api/packages?id=' + p.id), 'Parcel removed'));
    const kids = [el('span', {}, el('b', { textContent: p.label }), el('small', { textContent: ' ' + p.carrier + ' · ' + p.tracking }),
      el('br'), el('small', { textContent: p.status_text + (p.note ? ' · ' + p.note : '') }))];
    const acts = el('span', { className: 'actions' });
    if (typeof p.track_url === 'string' && p.track_url.startsWith('https://')) {
      acts.append(el('a', { className: 'btn', href: p.track_url, target: '_blank', rel: 'noopener noreferrer', textContent: 'Track' }));
    }
    acts.append(sel, rm);
    return el('div', { className: 'item' }, ...kids, acts);
  }));
};

