/* ---------- Connections of the board ---------- */

/** What is shown of each state. Those that have finished are only counted. */
const CONNECTION_STATES = {
  opening: ['opening', 'warn', 'The other end has not answered yet'],
  pending: ['waiting', 'warn', 'The program has not attended to it yet'],
  open: ['open', 'good', ''],
  left: ['left', 'warn', 'The other end has finished, but the program has not'],
  closing: ['closing', '', 'The program has finished, but the other end has not'],
  lost: ['lost', 'bad', 'It does not work any more, but the program still has it'],
};

function connectionsTool(view) {
  const list = h('div', {}), note = h('span', { class: 'muted small' }), ports = h('div', {});
  view.main.append(card('Connections', note, list), card('Ports open on the board', null, ports));
  const owner = (program) => program === '' ? h('span', { class: 'muted' }, 'ZeroOS') : program === null ? h('span', { class: 'muted' }, 'already closed') : h('span', { class: 'name' }, program);
  // The kernel goes last: this page is always there.
  const byProgram = (one, other) => !one.program - !other.program || (one.program ?? '').localeCompare(other.program ?? '');
  let last = null;
  const draw = () => {
    const shown = last.connections.filter(({ state }) => state !== 'finished').sort(byProgram);
    const finished = last.connections.length - shown.length;
    note.textContent = [`${shown.length} now`, finished && `${finished} finished in the last minute`].filter(Boolean).join(' · ');
    const rows = shown.map(({ port, address, remote, incoming, state, unread, unsent, seconds, program }) => {
      const [title, kind, meaning] = CONNECTION_STATES[state];
      const details = [meaning, unread && `${size(unread)} that the program has not read`, unsent && `${size(unsent)} on the way`].filter(Boolean);
      const way = incoming ? `comes in by port ${port}` : `goes out to port ${remote}${USUAL_PORTS[remote] ? ` (${USUAL_PORTS[remote]})` : ''}`;
      const { address: own, gateway } = status?.network ?? {};
      const who = [knownNames.get(address), address === own && 'this board', address === gateway && 'gateway'].filter(Boolean).join(' · ');
      return h('tr', {}, h('td', {}, owner(program), h('div', { class: 'muted small' }, way)),
        h('td', {}, h('div', { class: 'mono nowrap' }, address), h('div', { class: 'muted small' }, who)),
        h('td', {}, badge(title, kind), details.map((text) => h('div', { class: 'muted small' }, text))),
        h('td', { class: 'right nowrap wide-only' }, seconds === null ? '—' : duration(seconds)));
    });
    list.replaceChildren(rows.length ? table(['Program', 'With', 'State', ['For', 'right wide-only']], rows) : empty('There are no connections.'));
    ports.replaceChildren(table(['Port', 'Program', ['Connections', 'right']], last.ports.sort((one, other) => one.port - other.port).map(({ port, program }) =>
      h('tr', {}, h('td', {}, port), h('td', {}, owner(program)), h('td', { class: 'right' }, shown.filter((connection) => connection.incoming && connection.port === port).length)))));
  };
  const findName = nameFinder(view, draw);
  view.every(2000, async () => {
    last = await board.json('net-connections');
    if (view.isOver) return;
    for (const { address, state } of last.connections) if (state !== 'finished' && address !== status?.network?.address) findName(address);
    draw();
  });
}
