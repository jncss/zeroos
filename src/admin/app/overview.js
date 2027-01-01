function overview(view) {
  const content = h('div', { class: 'grid' });
  view.main.append(content);
  view.actions.append(button('Restart', 'restart', restartBoard), button('Turn off', 'power', powerOff, 'danger'));
  const stat = (name, title, value, unit, note, picture) => h('section', { class: 'card third' }, h('div', { class: 'stat' },
    h('div', { class: 'label' }, icon(name), title), h('div', { class: 'value' }, value, unit && h('small', {}, unit)),
    h('div', { class: 'note muted small' }, note), picture));
  const draw = () => {
    if (!status) return;
    const { trial, network, wifi: link } = status;
    const used = status.memory_total - status.memory_free;
    const load = history.cpu.at(-1);
    const problems = [[0, 'the voltage is too low'], [1, 'the clock is limited'], [2, 'the clock is lowered'], [3, 'it is too hot']]
      .filter(([bit]) => status.throttling >> bit & 1).map(([, text]) => text);
    const before = [[16, 'low voltage'], [18, 'lowered clock'], [19, 'too hot']].filter(([bit]) => status.throttling >> bit & 1).map(([, text]) => text);
    content.replaceChildren(...[
      stat('cpu', 'Processor', load === undefined ? '…' : Math.round(load * 100), '%', status.clock ? `${Math.round(status.clock / 1e6)} MHz` : '', chart(history.cpu)),
      stat('memory', 'Memory', size(used).split(' ')[0], size(used).split(' ')[1], `of ${size(status.memory_total)}`, chart(history.memory)),
      stat('heat', 'Temperature', status.temperature ? (status.temperature / 1000).toFixed(1) : '—', '°C', problems.length ? sentence(problems.join(', ')) : before.length ? `Since the start: ${before.join(', ')}` : 'No problems', chart(history.heat.map((value) => value - 20), 65)),
      stat('card', 'microSD card', storage ? size(storage.size - storage.free).split(' ')[0] : '…', storage && size(storage.size - storage.free).split(' ')[1], storage && `of ${size(storage.size)}`, storage && bar(1 - storage.free / storage.size, [.85, .95])),
      card('System', null, body(pairs([
        ['Board', about?.model], ['Serial number', about && h('span', { class: 'mono' }, about.serial)],
        ['ZeroOS', about && `version ${about.version}`],
        ['Kernel and settings', trial.active ? badge(`new ${trial.subject} on trial`, 'warn') : badge('usual', 'good')],
        ['Running for', duration(status.uptime / 1000)], ['Last start', about && (about.restarted ? 'restarted' : 'plugged in')],
        ['Date and time', status.local || 'not known yet'], ['Firmware', about?.firmware?.split(' ')[0]],
      ]))),
      h('div', { class: 'grid' }, card('Network', null, body(pairs([
        ['Wi-Fi', link && h('span', {}, link.name, ' ', signalBars(link.signal))],
        ['Channel and security', link && `${link.channel}, ${link.security}`],
        ['Connected for', link && duration(link.seconds)],
        ['Name', network?.name], ['Address', network && `${network.address}/${network.prefix}`],
        ['Gateway', network?.gateway], ['MAC', link && h('span', { class: 'mono' }, link.mac)],
      ]))), card('Cores', null, body(h('div', { class: 'cores' }, (status.load ?? status.cores.map(() => 0)).map((share, i) =>
        h('div', {}, h('span', { class: 'muted' }, `Core ${i}`), bar(share), h('span', {}, percent(share)))))))),
    ].filter(Boolean));
    for (const element of content.lastChild.children) element.style.gridColumn = 'span 12';
  };
  view.onstatus = draw;
  draw();
  view.load(async () => { about = await board.json('about'); draw(); });
  view.load(async () => { storage = await board.json('storage'); draw(); });
}
