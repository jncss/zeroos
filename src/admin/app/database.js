/* ---------- Databases ---------- */

const isDatabase = (content) => decoder.decode(content.subarray(0, 8)) === 'GOISAM\0\x01';
/** The address in this page of something of the card. */
const addressOf = (section, path) => `#${section}${path.split('/').map(encodeURIComponent).join('/')}`;

/** Asks the board for something of the database in a file. */
const askDatabase = async (path, action, request = {}, limit = undefined) =>
  JSON.parse(decoder.decode(await board.ask(action, [path], utf8(JSON.stringify(request)), limit)));

/** A database of the card: its tables, and the records or the structure of one of them. */
function database(view, path) {
  if (!path) return void (location.hash = '#files');
  view.subtitle(path);
  const aside = h('aside', {}), content = h('div', { class: 'records' });
  const shown = h('div', { class: 'logs tables' }, aside, content);
  const crumbs = h('div', { class: 'crumbs grow' }, pathButtons(path, (to) => to === path ? refresh() : (location.hash = addressOf('files', to))));
  view.main.append(h('section', { class: 'card' }, h('header', {}, crumbs, iconButton('Read again', 'restart', () => refresh())), shown));

  let tables = [], chosen = null, info = null, isStructure = false;
  /** Each time that something else is going to be shown, so that what was being read before is not. */
  let turn = 0;
  const place = () => ({ path, table: chosen, info, tables, done: () => refresh(), go: (other, where) => attempt(() => choose(other, where)) });
  const open = (key, isCopy) => attempt(() => openRecord(place(), key, isCopy));
  const records = recordPages(view, path, open);

  /** Draws what goes around the records or the structure. */
  function draw() {
    const tab = (name, isIt) => h('button', { type: 'button', role: 'tab', 'aria-selected': String(isIt === isStructure), onclick: () => {
      isStructure = isIt;
      draw();
      if (!isIt) attempt(() => records.start(chosen, info));
    } }, name);
    content.replaceChildren(
      h('div', { class: 'tools' }, h('div', { class: 'tabs', role: 'tablist' }, tab('Records', false), tab('Structure', true)), h('span', { class: 'grow' }),
        isStructure ? tableButtons(place(), change) : [button('Filter', 'search', () => records.filter()), button('Add', 'plus', () => open(null), 'primary')]),
      ...(isStructure ? structureOf(place(), change) : records.elements));
  }
  function drawTables() {
    aside.replaceChildren(...tables.map(({ name, count, exact }) => {
      const link = h('button', { type: 'button', onclick: () => attempt(() => choose(name)) }, h('span', { class: 'grow' }, name), h('span', { class: 'muted small' }, `${count}${exact ? '' : '+'}`));
      mark(link, name === chosen);
      return link;
    }), button('New table', 'plus', () => newTable(change), 'add'));
  }
  /** Changes the structure, and then shows a table: the same one, if nothing else is told. */
  async function change(request, next = chosen) {
    // With many records, it takes long.
    await askDatabase(path, 'db-change', { table: chosen, ...request }, 20 * 60000);
    if (next !== chosen) isStructure = true;
    chosen = next;
    await refresh();
  }

  /** Shows a table. `where` gives the conditions, from what the table is like. */
  async function choose(name, where = null) {
    const own = ++turn;
    const found = await askDatabase(path, 'db-table', { table: name });
    if (own !== turn) return;
    [chosen, info, isStructure] = [name, found, isStructure && !where];
    drawTables();
    draw();
    if (!isStructure) await records.start(name, info, where?.(found));
  }
  /** Reads everything again, and stays in the same place. */
  const refresh = () => attempt(async () => {
    const own = ++turn;
    try {
      const found = await askDatabase(path, 'db-tables');
      if (own !== turn) return;
      tables = found;
    } catch (error) {
      if (!chosen) shown.replaceWith(empty(sentence(explain(error))));
      throw error;
    }
    if (!tables.length) {
      [chosen, info] = [null, null];
      drawTables();
      return void content.replaceChildren(empty('The database has no tables yet: add one with “New table”'));
    }
    if (!tables.some(({ name }) => name === chosen)) return choose(tables[0].name);
    const found = await askDatabase(path, 'db-table', { table: chosen });
    if (own !== turn) return;
    info = found;
    drawTables();
    draw();
    if (!isStructure) await records.refresh(chosen, info);
  });
  refresh();
}
