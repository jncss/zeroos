function logs(view) {
  view.subtitle('The messages of each start, saved on the card');
  const output = h('div', { class: 'console', tabindex: 0 });
  const filter = h('input', { type: 'search', placeholder: 'Filter', 'aria-label': 'Filter', oninput: () => draw() });
  const from = h('select', { 'aria-label': 'Who writes', onchange: () => draw() }, h('option', { value: '' }, 'Everybody'));
  const onlyProblems = toggle('Only problems', () => draw()), withDetails = toggle('Details', () => draw());
  const list = h('aside', {});
  let text = '', chosen = null;

  /** The names in the messages, to choose one. */
  const fillFrom = (lines) => {
    const names = [...new Set(lines.map(({ origin }) => origin).filter(Boolean))].sort();
    if (from.value && from.value !== '|' && !names.includes(from.value)) names.push(from.value);
    if (from.dataset.names === names.join(' ')) return;
    from.dataset.names = names.join(' ');
    const old = from.value;
    const option = (value, name) => h('option', { value }, name);
    const others = names.filter((name) => !SYSTEM_ORIGINS[name]);
    from.replaceChildren(option('', 'Everybody'), option('|', 'What the programs write'),
      h('optgroup', { label: 'System' }, names.filter((name) => SYSTEM_ORIGINS[name]).map((name) => option(name, SYSTEM_ORIGINS[name]))),
      others.length ? h('optgroup', { label: 'Programs' }, others.map((name) => option(name, name))) : '');
    from.value = old;
  };
  const draw = () => {
    const wanted = filter.value.toLowerCase(), who = from.value;
    const isOnlyProblems = isPressed(onlyProblems), hasDetails = isPressed(withDetails);
    // The first line only has the number.
    const lines = text.replace(/^log \d+\n/, '').replace(/\n$/, '').split('\n').map(logLine);
    fillFrom(lines);
    const isWanted = (line) => (hasDetails || line.level !== 'detail') && (!isOnlyProblems || line.level === 'bad' || line.level === 'warn')
      && (!who || (who === '|' ? line.isProgram : line.origin === who))
      && (!wanted || `${line.time ?? ''} ${line.label ?? ''} ${line.origin ?? ''} ${line.text}`.toLowerCase().includes(wanted));
    const shown = [];
    let day = null;
    for (const line of lines) {
      if (line.day) { day = line; continue; }
      if (!isWanted(line)) continue;
      // Only the days that have something.
      if (day) shown.push(logElement(day));
      day = null;
      shown.push(logElement(line, wanted));
    }
    output.replaceChildren(...shown.length ? shown : [h('div', { class: 'time' }, text ? 'There is nothing like that here' : '')]);
  };
  const choose = (number) => attempt(async () => {
    chosen = number;
    for (const item of list.children) mark(item, item.dataset.number === String(number));
    const content = decoder.decode(await board.ask('log', [number]));
    if (chosen !== number) return;
    text = content;
    draw();
    output.scrollTop = output.scrollHeight;
  });
  view.actions.append(button('Download', 'download', () => { if (text) save(`log-${String(chosen).padStart(4, '0')}.txt`, utf8(text)); }));
  view.main.append(h('section', { class: 'card' }, h('header', { class: 'log-tools' }, h('h2', { class: 'grow' }, 'Messages'), onlyProblems, withDetails, from, filter), h('div', { class: 'logs' }, list, output)));
  view.load(async () => {
    const all = (await board.json('logs')).reverse();
    list.replaceChildren(...all.map(({ number, size: bytes, date, errors, warnings }, i) => {
      const element = h('button', { type: 'button', onclick: () => choose(number) }, h('span', { class: 'grow' }, `Log ${number}${i ? '' : ', the current one'}`, h('span', { class: 'muted small' }, date || size(bytes))),
        errors ? h('span', { class: 'badge bad', title: plural(errors, 'error') }, errors) : '', warnings ? h('span', { class: 'badge warn', title: plural(warnings, 'warning') }, warnings) : '');
      element.dataset.number = number;
      return element;
    }));
    if (all.length) await choose(all[0].number);
    else output.replaceChildren(h('div', { class: 'time' }, 'The board is not saving any log'));
  });
}
