/* ---------- Databases ---------- */

const isDatabase = (content) => decoder.decode(content.subarray(0, 8)) === 'GOISAM\0\x01';
/** The address in this page of something of the card. */
const addressOf = (section, path) => `#${section}${path.split('/').map(encodeURIComponent).join('/')}`;

/** A database of the card: its tables, and the records or the structure of one of them. */
function database(view, path) {
  /** Records that are asked for at once. */
  const STEP = 100;
  if (!path) return void (location.hash = '#files');
  view.subtitle(path);
  const aside = h('aside', {}), content = h('div', { class: 'records' });
  const shown = h('div', { class: 'logs tables' }, aside, content);
  const crumbs = h('div', { class: 'crumbs grow' }, pathButtons(path, (to) => to === path ? refresh() : (location.hash = addressOf('files', to))));
  view.main.append(h('section', { class: 'card' }, h('header', {}, crumbs, iconButton('Read again', 'restart', () => refresh())), shown));

  let tables = [], chosen = null, info = null, isStructure = false;
  /** What is being shown. Without an index, `any` lets the board choose the quickest one. */
  let search = null;
  let rows = [], next = '', turn = 0;
  const newSearch = (where = []) => ({ index: null, any: true, reverse: false, where });

  const grid = h('div', {}), count = h('span', { class: 'muted small' }), chips = h('div', { class: 'chips' });
  const more = button('Show more', null, () => attempt(() => read(rows.length + STEP, true)));
  const moreHolder = h('div', { class: 'more hidden' }, more);
  // When it can be seen, there is no need to press it.
  const watcher = new IntersectionObserver(([{ isIntersecting }]) => { if (isIntersecting && !more.disabled) more.click(); });
  watcher.observe(moreHolder);

  const place = () => ({ path, table: chosen, info, done: () => refresh(), go: (other, where) => attempt(() => choose(other, where)) });
  const open = (key, isCopy) => attempt(() => openRecord(place(), key, isCopy));
  const change = (changes) => attempt(() => { search = { ...search, ...changes }; return start(); });

  /** Reads records until there are some, from the start or after the last ones. */
  async function read(wanted, isMore = false) {
    const own = ++turn;
    let found = isMore ? rows : [], from = isMore ? next : '';
    more.disabled = true;
    try {
      do {
        const page = await askDatabase(path, 'db-rows', { table: chosen, ...search, where: search.where.map(({ shown, ...test }) => test), after: from, count: Math.min(500, wanted - found.length) });
        if (own !== turn || view.isOver) return;
        found = [...found, ...page.rows];
        from = page.next;
        [rows, next] = [found, from];
        // With a filter, it may take several goes to find them.
        draw(page.index);
      } while (from && found.length < wanted);
    } finally { if (own === turn) more.disabled = false; }
    await countAll(own);
  }
  async function countAll(own, isWhole = false) {
    if (!next) return void (count.textContent = plural(rows.length, 'record'));
    let total = 0, from = '';
    do {
      const part = await askDatabase(path, 'db-count', { table: chosen, ...search, where: search.where.map(({ shown, ...test }) => test), after: from });
      if (own !== turn || view.isOver) return;
      total += part.count;
      from = part.next;
      count.textContent = from ? `More than ${total} records` : plural(total, 'record');
    } while (from && isWhole);
    if (from) count.append(' ', h('button', { class: 'link', type: 'button', onclick: () => attempt(() => countAll(own, true)) }, 'Count all'));
  }

  /** The records, in the order of an index, or of the key if it is null. */
  function draw(index) {
    const order = info.indexes.find(({ name }) => name === index)?.fields ?? info.key;
    const keys = new Set(info.key.map(({ name }) => name));
    const head = (field) => {
      const isFirst = order[0].name === field.name;
      const other = info.key[0].name === field.name ? { name: null } : info.indexes.find(({ fields }) => fields[0].name === field.name);
      const arrow = isFirst && icon(order[0].descending === search.reverse ? 'up' : 'down');
      const name = [field.name, arrow];
      return h('th', { class: isNumeric(field) ? 'right' : '', 'aria-sort': isFirst ? (order[0].descending === search.reverse ? 'ascending' : 'descending') : null }, isFirst || other
        ? h('button', { type: 'button', class: 'link', title: `Sort by ${field.name}`, onclick: () => change(isFirst ? { any: false, index, reverse: !search.reverse } : { any: false, index: other.name, reverse: false }) }, name) : name);
    };
    const cell = (field, text, key) => {
      const value = text === null ? h('span', { class: 'muted' }, 'null') : text.endsWith('…') && field.kind === 'bytes' ? `0x${text}` : valueText(field, text);
      return h('td', { class: isNumeric(field) ? 'right' : '' }, keys.has(field.name) ? h('button', { type: 'button', class: 'link', onclick: (event) => { event.stopPropagation(); open(key); } }, value) : value);
    };
    const list = rows.map(({ key, cells }) => h('tr', { onclick: () => open(key) }, info.fields.map((field, i) => cell(field, cells[i], key))));
    const wasAt = grid.firstChild?.scrollLeft ?? 0;
    grid.replaceChildren(h('div', { class: 'scroll' }, h('table', { class: 'grid-table' }, h('thead', {}, h('tr', {}, info.fields.map(head))), h('tbody', {}, list))),
      ...(rows.length ? [] : [empty(next ? 'Looking for records…' : search.where.length ? 'No record is like this' : 'The table has no records')]));
    grid.firstChild.scrollLeft = wasAt;
    moreHolder.classList.toggle('hidden', !next);
    chips.replaceChildren(...search.where.map((test, i) => h('span', { class: 'chip' },
      h('button', { type: 'button', class: 'link', title: 'Change it', onclick: () => filter(i) }, testText(test)),
      iconButton('Remove the filter', 'close', () => change({ where: search.where.toSpliced(i, 1) })))));
    chips.classList.toggle('hidden', !search.where.length);
  }
  async function filter(at) {
    const test = await askCondition(info.fields, search.where[at]);
    if (test) change({ where: search.where.toSpliced(at ?? search.where.length, at === undefined ? 0 : 1, test) });
  }

  const marksOf = (field) => [
    info.key.some(({ name }) => name === field.name) && 'key', field.serial && `numbered by itself, the last one is ${info.serial}`, field.nullable && 'can be null',
    field.refers && `refers to ${field.refers}${field.cascade ? ', and is removed with it' : ''}`].filter(Boolean).join(' · ');
  const orderText = (fields) => fields.map(({ name, descending, simplified }) => `${name}${descending ? ', the largest first' : ''}${simplified ? ', without capital letters nor accents' : ''}`).join(' + ');
  const listOf = (...parts) => table(parts.slice(0, -1), parts.at(-1).map(([name, ...others]) => h('tr', {}, h('td', { class: 'name' }, name), others.map((text) => h('td', {}, text || '—')))));
  const structure = () => [
    listOf('Name', 'Type', 'Details', info.fields.map((field) => [field.name, kindName(field), marksOf(field)])),
    info.indexes.length > 0 && listOf('Index', 'Type', 'Fields', info.indexes.map(({ name, unique, fields }) => [name, unique ? 'without repeated values' : 'normal', orderText(fields)])),
  ];

  /** Draws what goes around the records, and reads them from the start. */
  async function start(wanted = STEP) {
    const tab = (name, isIt) => h('button', { type: 'button', role: 'tab', 'aria-selected': String(isIt === isStructure), onclick: () => { isStructure = isIt; attempt(() => start()); } }, name);
    content.replaceChildren(
      h('div', { class: 'tools' }, h('div', { class: 'tabs', role: 'tablist' }, tab('Records', false), tab('Structure', true)),
        ...(isStructure ? [] : [h('span', { class: 'grow' }), count, button('Filter', 'search', () => filter()), button('Add', 'plus', () => open(null), 'primary')])),
      ...(isStructure ? structure().filter(Boolean) : [chips, grid, moreHolder]));
    if (isStructure) return void turn++;
    await read(wanted);
  }
  function drawTables() {
    aside.replaceChildren(...tables.map(({ name, count, exact }) => {
      const link = h('button', { type: 'button', onclick: () => attempt(() => choose(name)) }, h('span', { class: 'grow' }, name), h('span', { class: 'muted small' }, `${count}${exact ? '' : '+'}`));
      mark(link, name === chosen);
      return link;
    }));
  }
  /** Shows a table. `where` gives the conditions, from what the table is like. */
  async function choose(name, where = null) {
    const found = await askDatabase(path, 'db-table', { table: name });
    [chosen, info, search, isStructure] = [name, found, newSearch(where?.(found)), isStructure && !where];
    grid.replaceChildren();
    drawTables();
    await start();
  }
  /** Reads everything again, and stays in the same place. */
  const refresh = () => attempt(async () => {
    try {
      tables = await askDatabase(path, 'db-tables');
    } catch (error) {
      if (!chosen) shown.replaceWith(empty(sentence(explain(error))));
      throw error;
    }
    if (!tables.length) return void content.replaceChildren(empty('The database has no tables'));
    if (!tables.some(({ name }) => name === chosen)) return choose(tables[0].name);
    info = await askDatabase(path, 'db-table', { table: chosen });
    drawTables();
    await start(Math.max(STEP, rows.length));
  });
  refresh();
}
