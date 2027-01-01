/* ---------- Devices of the local network ---------- */

const toTool = (tool, address) => () => { location.hash = `#network/${tool}/${address}`; };
/** Made up by the device, such as phones do, so that it cannot be followed. */
const isMadeUp = (mac) => (parseInt(mac.slice(0, 2), 16) & 2) !== 0;
const deviceBadges = (address) => [address === status?.network?.address && badge('this board', 'accent'), address === status?.network?.gateway && badge('gateway')];

function devicesTool(view) {
  const list = h('div', {}), note = h('span', { class: 'muted small' });
  const scan = button('Scan', 'search', () => attempt(async () => { await board.json('net-devices', 'scan'); await refresh(); }), 'primary');
  view.actions.append(scan);
  view.main.append(card('Devices', note, list));
  let last = null;
  const draw = () => {
    const isRunning = last?.running ?? false;
    scan.disabled = isRunning;
    scan.replaceChildren(...(isRunning ? [h('span', { class: 'spinner' }), `Scanning… ${last.progress}%`] : [icon('search'), 'Scan']));
    if (!last) return list.replaceChildren(empty('Press “Scan” to ask for every address of the network. It takes a few seconds.'));
    note.textContent = [plural(last.devices.length, 'device'), `${last.first} – ${last.last}${last.partial ? ', a part of the network' : ''}`, !isRunning && `${duration(last.age)} ago`].filter(Boolean).join(' · ');
    const own = status?.network?.address;
    const rows = last.devices.map(({ address, mac }) => h('tr', {},
      h('td', {}, h('div', { class: 'row links' }, code(address), deviceBadges(address)), h('div', { class: 'mono muted narrow-only nowrap' }, mac)),
      h('td', { class: 'name' }, address === own ? status.network.name : knownNames.get(address) ?? ''),
      h('td', { class: 'wide-only' }, h('div', { class: 'row links' }, h('span', { class: 'mono muted' }, mac), isMadeUp(mac) && h('span', { class: 'badge', title: 'The device has made it up, as phones do: it may change' }, 'private'))),
      h('td', { class: 'right' }, address !== own && button('Ping', null, toTool('ping', address)))));
    list.replaceChildren(table(['Address', 'Name', ['MAC', 'wide-only'], ''], rows));
  };
  const findName = nameFinder(view, draw);
  const refresh = async () => {
    last = await board.json('net-devices');
    if (view.isOver) return;
    for (const { address } of last?.devices ?? []) if (address !== status?.network?.address) findName(address);
    draw();
  };
  view.every(1000, refresh);
}

function neighborsTool(view) {
  const list = h('div', {});
  view.main.append(card('ARP table', h('span', { class: 'muted small' }, 'After a minute, the board asks for them again'), list));
  view.every(2000, async () => {
    const neighbors = await board.json('net-neighbors');
    const rows = neighbors.reverse().map(({ address, mac, valid, seconds }) => h('tr', {},
      h('td', {}, h('div', { class: 'row links' }, code(address), deviceBadges(address))), h('td', { class: 'mono nowrap' }, mac),
      h('td', { class: 'right nowrap wide-only' }, `${duration(seconds)} ago`), h('td', { class: 'right' }, valid ? badge('valid', 'good') : badge('old'))));
    list.replaceChildren(rows.length ? table(['Address', 'MAC', ['Heard', 'right wide-only'], ['State', 'right']], rows) : empty('The board has not talked to anybody yet.'));
  });
}
