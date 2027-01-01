function wifi(view) {
  view.subtitle('The network of the board and those nearby');
  const current = h('div', {}), list = h('div', {}), age = h('span', { class: 'muted small' });
  const scan = button('Scan', 'search', () => attempt(async () => { await board.json('networks', 'scan'); await refresh(); }), 'primary');
  view.actions.append(scan);
  view.main.append(card('Connection', null, body(current)), card('Networks nearby', age, list));
  view.onstatus = () => {
    const { wifi: link, network } = status;
    current.replaceChildren(link ? pairs([
      ['Network', link.second ? h('span', {}, `${link.name} `, badge('second network', 'warn')) : link.name], ['Signal', h('span', {}, `${link.signal} dBm `, signalBars(link.signal))], ['Channel', link.channel], ['Security', link.security],
      ['Access point', h('span', { class: 'mono' }, link.access_point)], ['Connected for', duration(link.seconds)],
      ['Name of the board', network?.name], ['Address', network && `${network.address}/${network.prefix}`], ['Gateway', network?.gateway], ['Name server', network?.dns],
    ]) : 'Not connected');
  };
  if (status) view.onstatus();
  const use = async (network) => {
    const input = h('input', { type: 'password', required: true, minlength: 8, maxlength: 63, autocomplete: 'off' });
    const place = h('select', {}, h('option', { value: '' }, 'First network'), h('option', { value: '2' }, 'Second network, for when the first one fails'));
    let password = null;
    const isChosen = await dialog({
      title: `Use ${network.name}`, accept: 'Next',
      content: [h('label', { class: 'field' }, 'Password of the network', input), h('label', { class: 'field' }, 'Use it as', place)],
      onsubmit: () => { password = input.value; },
    });
    if (!isChosen) return;
    await attempt(async () => {
      const old = decoder.decode(await board.ask('settings'));
      await saveSettings(old, setSetting(setSetting(old, `wifi.ssid${place.value}`, network.name), `wifi.password${place.value}`, password));
    });
    show();
  };
  const refresh = async () => {
    const result = await board.json('networks');
    scan.disabled = result.running;
    scan.replaceChildren(...(result.running ? [h('span', { class: 'spinner' }), 'Scanning…'] : [icon('search'), 'Scan']));
    age.textContent = result.error ? sentence(result.error) : result.age === null ? '' : `${duration(result.age)} ago`;
    const rows = result.networks.map((network) => h('tr', {},
      h('td', {}, h('div', { class: 'row' }, signalBars(network.signal), h('span', { class: network.name ? 'name' : 'muted' }, network.name || 'hidden name'),
        status?.wifi?.access_point === network.access_point && badge('connected', 'good'))),
      h('td', { class: 'right wide-only nowrap' }, `${network.signal} dBm`), h('td', { class: 'right wide-only' }, network.channel),
      h('td', {}, network.security), h('td', { class: 'mono muted wide-only' }, network.access_point),
      h('td', { class: 'right' }, network.name && network.security === 'WPA2/3' && (network.name !== status?.wifi?.name || status.wifi.second) && button('Use', null, () => use(network)))));
    list.replaceChildren(rows.length ? table(['Network', ['Signal', 'right wide-only'], ['Channel', 'right wide-only'], 'Security', ['Access point', 'wide-only'], ''], rows)
      : empty(result.running ? 'Listening to every channel…' : result.age === null ? 'Press “Scan” to look for networks. It does not cut the connection.' : 'There are no networks.'));
  };
  view.every(1000, refresh);
}
