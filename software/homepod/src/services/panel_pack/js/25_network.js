// ===== Network, watchdog, messages and PC link =====
{
  const dot = (state) => el('span', { className: 'dot ' + state });
  const yn = (v) => v ? 'yes' : 'no';
  async function netAction(path, body, msg) { return act(() => postJson(path, body), (r) => (r && r.message) || msg); }

  $('hs_off').onclick = () => netAction('/api/net/hotspot', { on: false }, 'Hotspot off');
  $('hs_on').onclick = () => netAction('/api/net/hotspot', { on: true }, 'Hotspot on');
  for (const a of ['on', 'off', 'refresh']) $('ad_' + a).onclick = () => netAction('/api/net/adblock', { action: a }, 'Ad-block ' + a);
  $('ex_on').onclick = () => netAction('/api/net/exitnode', { on: true }, 'Exit node on');
  $('ex_off').onclick = () => netAction('/api/net/exitnode', { on: false }, 'Exit node off');
  $('git_sync').onclick = () => act(() => postJson('/api/pc/git-sync', {}), 'Git sync requested');

  let wdList = [];
  const saveWd = (list) => act(() => postJson('/api/watchdog', { servers: list }), 'Saved');
  $('wd_add').onclick = () => {
    const s = { name: $('wd_name').value.trim(), kind: $('wd_kind').value, target: $('wd_target').value.trim(), enabled: true };
    saveWd(wdList.concat([s])).then(() => { $('wd_name').value = ''; $('wd_target').value = ''; });
  };
  $('wd_now').onclick = () => act(() => postJson('/api/watchdog', { check_now: true }), 'Checking now');

  LOADERS.net = async () => {
    const [n, w] = await Promise.all([api('/api/net'), api('/api/watchdog')]);
    const r = n.route;
    $('net_tiles').replaceChildren(
      tile('Default route', r ? r.active + (r.dev ? ' (' + r.dev + ')' : '') : 'unknown'),
      tile('Gateway', (r && r.gateway) || '-'),
      tile('Ethernet', r ? (r.ethernet_up ? 'up' : 'down') : '-'),
      tile('Wi-Fi', r ? (r.wifi_up ? 'up' : 'down') : '-'));
    $('net_note').textContent = r ? (r.on_backup ? 'The cable is out: Wi-Fi is carrying the traffic.' : '') : 'Route information is not available on this machine.';
    const h = n.hotspot, s = h.status;
    $('hs_state').textContent = !h.available ? 'Hotspot control is not available on this machine.' : s ? (s.on ? 'The hotspot is on.' : 'The hotspot is off.') : (h.error || '');
    $('hs_off').disabled = $('hs_on').disabled = !h.available;
    $('hs_info').hidden = !h.available;
    if (h.available) {
      $('hs_tiles').replaceChildren(tile('Network name', h.ssid), tile('Password', h.password));
      if (!$('wifi_qr').dataset.ssid || $('wifi_qr').dataset.ssid !== h.ssid + h.password) { $('wifi_qr').src = '/api/net/wifi-qr.png?' + Date.now(); $('wifi_qr').dataset.ssid = h.ssid + h.password; }
      $('wifi_qr').hidden = false;
    }
    const clients = (s && s.clients) || [];
    $('hs_none').hidden = clients.length > 0;
    $('hs_clients').replaceChildren(...clients.map((c) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: c.ip || c.mac }), el('small', { textContent: c.mac })))));
    $('ad_state').textContent = s && s.adblock != null ? 'Ad-block is ' + (s.adblock ? 'on (' + (s.adblock_entries || 0) + ' entries)' : 'off') + '.' : 'Ad-block: not available.';
    $('ex_state').textContent = s && s.exit_node != null ? 'Tailscale exit node: ' + (s.exit_node ? 'advertised' : 'not advertised') + '.' : 'Tailscale exit node: not available.';
    for (const id of ['ad_on', 'ad_off', 'ad_refresh', 'ex_on', 'ex_off']) $(id).disabled = !h.available;
    const u = n.usb;
    $('usb_tiles').replaceChildren(tile('usb0', u.present ? (u.up ? 'up' : 'down') : 'not on this device'), tile('PC reachable', yn(u.peer)));
    wdList = w.servers.map((x) => ({ name: x.name, kind: x.kind, target: x.target, enabled: x.enabled }));
    $('wd_list').replaceChildren(...w.servers.map((x, i) => el('div', { className: 'item' },
      dot(x.state),
      el('div', { className: 'main' }, el('b', { textContent: x.name + ' (' + x.kind + ')' }),
        el('small', { textContent: x.target + ' - ' + x.state + (x.detail ? ': ' + x.detail : '') + (x.down_for ? ' (down ' + x.down_for + ')' : '') + (x.cert_days != null ? ', certificate ' + x.cert_days + ' days' : '') })),
      el('button', { className: 'btn quiet', type: 'button', textContent: x.enabled ? 'Pause' : 'Enable', onclick: () => saveWd(wdList.map((y, j) => j === i ? { ...y, enabled: !y.enabled } : y)) }),
      el('button', { className: 'btn quiet', type: 'button', textContent: 'Remove', onclick: () => saveWd(wdList.filter((_, j) => j !== i)) }))));
  };

  $('pc_send').onclick = () => { const t = $('pc_chat').value.trim(); if (t) act(() => postJson('/api/pc/chat', { text: t }), 'Sent').then(() => { $('pc_chat').value = ''; }); };
  $('pc_shot').onclick = () => act(() => postJson('/api/pc/screenshot', {}), 'Screenshot requested');
  $('pc_nl_on').onclick = () => act(() => postJson('/api/pc/nightlight', { on: true }), 'Night light on');
  $('pc_nl_off').onclick = () => act(() => postJson('/api/pc/nightlight', { on: false }), 'Night light off');
  $('pc_bri').onclick = () => act(() => postJson('/api/pc/brightness', { output: $('pc_out').value.trim() || 'DP-1', percent: +$('pc_pct').value }), 'Brightness sent');
  $('find_phone').onclick = () => act(() => postJson('/api/ntfy', { action: 'find_phone' }), 'Ringing your phone');
  $('ntfy_test').onclick = () => act(() => postJson('/api/ntfy', { action: 'test' }), 'Test push sent');

  LOADERS.msg = async () => {
    const [pc, clip, nt, mx, later] = await Promise.all([api('/api/pc'), api('/api/clipboard'), api('/api/ntfy'), api('/api/matrix'), api('/api/later')]);
    const t = pc.telemetry;
    $('pc_tiles').replaceChildren(
      tile('Link', !pc.enabled ? 'off (no token)' : pc.connected ? 'connected' : 'not connected'),
      tile('CPU', t && t.cpu_temp_c != null ? Math.round(t.cpu_temp_c) + ' C' : '-'),
      tile('GPU', t && t.gpu_temp_c != null ? Math.round(t.gpu_temp_c) + ' C' : '-'),
      tile('RAM', t ? Math.round(t.ram_used_mb / 1024 * 10) / 10 + ' / ' + Math.round(t.ram_total_mb / 1024) + ' GB' : '-'));
    for (const id of ['pc_send', 'pc_shot', 'pc_nl_on', 'pc_nl_off', 'pc_bri']) $(id).disabled = !pc.connected;
    $('drop_none').hidden = pc.drops.length > 0;
    $('drop_list').replaceChildren(...pc.drops.map((d) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: d.content }), el('small', { textContent: d.kind + ' - ' + d.time })))));
    $('clip_none').hidden = clip.entries.length > 0;
    $('clip_list').replaceChildren(...clip.entries.map((c) => el('div', { className: 'item' }, el('div', { className: 'main' }, el('b', { textContent: c })))));
    $('ntfy_state').textContent = nt.configured ? 'Push notifications are on.' : 'Push notifications are off: set [ntfy] server and topic.';
    $('find_phone').disabled = $('ntfy_test').disabled = !nt.configured;
    $('mx_state').textContent = !mx.configured ? 'Matrix is off: ' + (mx.note || '') : 'Matrix: ' + (mx.connected ? 'connected' : 'not connected') + (mx.last_error ? ' (' + mx.last_error + ')' : '') + '. Commands needing a password: ' + (mx.commands_enabled ? 'on' : 'off') + '.';
    $('mx_note').textContent = mx.configured ? (mx.encrypted_rooms.length ? 'Encrypted rooms are not supported and are not read: ' + mx.encrypted_rooms.join(', ') + '. ' : '') + 'Voice calls are not available yet; calls are rejected with a text.' : '';
    $('later_none').hidden = later.items.length > 0;
    $('later_list').replaceChildren(...later.items.map((i) => el('div', { className: 'item' },
      el('div', { className: 'main' }, el('b', { textContent: i.text }), el('small', { textContent: i.time })),
      el('button', { className: 'btn quiet', type: 'button', textContent: 'Delete', onclick: () => act(() => del('/api/later?id=' + i.id), 'Deleted') }))));
  };
}

