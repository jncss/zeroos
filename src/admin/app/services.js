/* ---------- What the devices of the local network offer ---------- */

/** The usual kinds. The rest are shown as they are. */
const SERVICE_KINDS = {
  _http: 'web page', _https: 'web page, with https', _ipp: 'printer', _ipps: 'printer, encrypted', _printer: 'printer (LPD)', '_pdl-datastream': 'printer (direct)',
  _uscan: 'scanner', _uscans: 'scanner, encrypted', _scanner: 'scanner', _airplay: 'AirPlay', _raop: 'AirPlay, sound', _googlecast: 'Google Cast', '_spotify-connect': 'Spotify Connect',
  _smb: 'shared folders', _afpovertcp: 'shared folders (Apple)', _nfs: 'shared folders (NFS)', _ssh: 'SSH', '_sftp-ssh': 'SFTP', _rfb: 'remote desktop (VNC)', _hap: 'HomeKit', _mqtt: 'MQTT',
  _workstation: 'computer', '_companion-link': 'Apple device', _matter: 'Matter', '_home-assistant': 'Home Assistant',
};
const describeService = (kind) => SERVICE_KINDS[kind.split('.')[0].toLowerCase()] ?? kind;
/** The details that say which device it is, as each kind calls them. */
const modelOf = (text) => ['ty', 'md', 'model', 'am'].map((key) => text.find((line) => line.toLowerCase().startsWith(`${key}=`))?.slice(key.length + 1)).find(Boolean) ?? '';
/** Where a browser can open it, if it is a page. */
function linkOf({ kind, address, port, text }) {
  const scheme = { _http: 'http', _https: 'https' }[kind.split('.')[0].toLowerCase()];
  if (!scheme || !address || !port) return null;
  const path = text.find((line) => /^path=/i.test(line))?.slice(5) ?? '';
  return new URL(`${scheme}://${address}:${port}/${encodeURI(path.replace(/^\/+/, ''))}`).href;
}

function servicesTool(view) {
  const list = h('div', {}), note = h('span', { class: 'muted small' });
  const scan = button('Search', 'search', () => attempt(async () => { await board.json('net-services', 'scan'); await refresh(); }), 'primary');
  view.actions.append(scan);
  view.main.append(card('Services', note, list));
  const draw = (last) => {
    const isRunning = last?.running ?? false;
    scan.disabled = isRunning;
    scan.replaceChildren(...(isRunning ? [h('span', { class: 'spinner' }), `Searching… ${last.progress}%`] : [icon('search'), 'Search']));
    if (!last) return list.replaceChildren(empty('Press “Search” to ask the devices of the network what they offer: printers, televisions, shared folders… It takes a few seconds.'));
    note.textContent = [plural(last.services.length, 'service'), !isRunning && `${duration(last.age)} ago`].filter(Boolean).join(' · ');
    const services = last.services.map((service) => ({ ...service, what: describeService(service.kind) }))
      .sort((one, other) => one.what.localeCompare(other.what) || one.name.localeCompare(other.name));
    const rows = services.map((service) => {
      const { name, what, host, address, port, text } = service;
      const model = modelOf(text), link = linkOf(service);
      return h('tr', {}, h('td', {}, h('div', { class: 'name' }, name), h('div', { class: 'muted small' }, [what, model !== name && model].filter(Boolean).join(' · '))),
        h('td', {}, h('div', { class: 'mono nowrap' }, address ? `${address}${port ? `:${port}` : ''}` : port || '—'), h('div', { class: 'muted small' }, host)),
        h('td', { class: 'right' }, link && h('a', { href: link, target: '_blank', rel: 'noopener noreferrer' }, 'Open')));
    });
    list.replaceChildren(rows.length ? table(['Service', 'Device', ''], rows) : empty(isRunning ? 'Nobody has answered yet.' : 'No device says that it offers anything.'));
  };
  const refresh = async () => {
    const last = await board.json('net-services');
    if (!view.isOver) draw(last);
  };
  view.every(1000, refresh);
}
