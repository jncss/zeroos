/* ---------- The records of a table, in pages ---------- */

const PAGE_SIZES = [25, 50, 100, 250, 500];

/**
 * The records of a table, sorted and filtered. The board only reads those of the page that is seen: each page is
 * asked for from the position of the first or the last record of the one before.
 */
function recordPages(view, path, open) {
  let table = null, info = null, search = null, size = 50;
  /** Each search, and each page, has a number, so that what comes late is not shown. */
  let turn = 0, searchTurn = 0;
  /**
   * The page that is shown: how it was asked for, its `rows`, the positions of the `first` one and where the
   * `next` ones start, if there are any, and how many records go `before`.
   */
  let page = null;
  /** How many records there are, as far as they have been counted. */
  let total = { count: 0, isExact: false };
  const START = { from: '', isBack: false };

  const grid = h('div', { class: 'grid-holder' }), chips = h('div', { class: 'chips hidden' }), label = h('span', { class: 'muted small grow', role: 'status' });
  const go = (title, name, action) => iconButton(title, name, () => attempt(() => load(action())));
  const buttons = {
    first: go('First page', 'first', () => START),
    previous: go('Previous page', 'previous', () => ({ from: page.first, isBack: true, end: page.before })),
    next: go('Next page', 'next', () => ({ from: page.next, isBack: false, before: page.before + page.rows.length })),
    last: go('Last page', 'last', lastPage),
  };
  const sizes = h('select', { 'aria-label': 'Records in each page', onchange: () => { size = Number(sizes.value); attempt(() => load(START)); } },
    PAGE_SIZES.map((count) => h('option', { value: count }, `${count} per page`)));
  sizes.value = size;
  const pager = h('div', { class: 'pager' }, label, sizes, h('div', { class: 'row' }, Object.values(buttons)));

  /** The pages before it are whole, as if it had been reached one by one. */
  function lastPage() {
    return { from: '', isBack: true, end: total.count, count: total.count % size || size, isLast: true };
  }
  const query = () => ({ table, ...search, where: search.where.map(({ shown, ...test }) => test) });

  /** Shows a page: the records after a position or, if it goes back, those before it. */
  async function load(request) {
    const own = ++turn, count = request.count ?? size;
    const { isBack } = request;
    let rows = [], from = request.from, first = '', last = '', index = null;
    for (const element of Object.values(buttons)) element.disabled = true;
    try {
      // With a filter, it may take several goes to find them.
      do {
        const part = await askDatabase(path, 'db-rows', { ...query(), reverse: search.reverse !== isBack, after: from, count: count - rows.length });
        if (own !== turn || view.isOver) return;
        rows = rows.concat(part.rows);
        [from, index, first, last] = [part.next, part.index, first || part.first, part.last || last];
        if (from && rows.length < count) label.textContent = `Looking for records… ${rows.length || ''}`;
      } while (from && rows.length < count);
      // The start has been reached: the first page is whole.
      if (isBack && !from && rows.length < count && !request.isLast) return await load(START);
      if (isBack) {
        const before = from ? Math.max(0, request.end - rows.length) : 0;
        page = { request, rows: rows.reverse(), first: last, next: request.from && first, before, index };
      } else if (rows.length || !request.from) {
        page = { request, rows, first, next: from, before: request.before ?? 0, index };
      } else {
        // None of those that were left is like the filter.
        page.next = '';
      }
      if (!page.next && !isBack) total = { count: page.before + page.rows.length, isExact: true };
      draw();
    } finally { if (own === turn) update(); }
  }
  /** Counts the records, for as long as the board gives for one request. */
  async function countAll(isWhole = false) {
    const own = searchTurn;
    let count = 0, from = '';
    do {
      const part = await askDatabase(path, 'db-count', { ...query(), after: from });
      if (own !== searchTurn || view.isOver || total.isExact) return;
      count += part.count;
      from = part.next;
      total = { count, isExact: !from };
      update();
    } while (from && isWhole);
  }

  /** What goes below the records. */
  function update() {
    if (!page) return;
    const { rows, before, next, request } = page;
    buttons.first.disabled = buttons.previous.disabled = !before;
    buttons.next.disabled = !next;
    buttons.last.disabled = !next || !total.isExact;
    buttons.last.title = next && !total.isExact ? 'Last page: the records have to be counted first' : 'Last page';
    const range = rows.length ? `${before + 1}–${before + rows.length} of ` : '';
    // Those that are seen may be more than those that have been counted.
    const known = Math.max(total.count, before + rows.length);
    label.replaceChildren(total.isExact ? range + plural(known, 'record') : `${range}more than ${plural(known, 'record')} `,
      ...(total.isExact || request.isLast ? [] : [h('button', { class: 'link', type: 'button', onclick: (event) => { event.target.disabled = true; attempt(() => countAll(true)); } }, 'Count all')]));
  }

  const change = (changes) => attempt(() => { search = { ...search, ...changes }; return restart(); });
  function draw() {
    const { rows, index } = page;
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
    grid.replaceChildren(h('div', { class: 'scroll' }, h('table', { class: 'grid-table' }, h('thead', {}, h('tr', {}, info.fields.map(head))), h('tbody', {}, list)),
      ...(rows.length ? [] : [empty(search.where.length ? 'No record is like this' : 'The table has no records')])));
    grid.firstChild.scrollLeft = wasAt;
  }
  function drawChips() {
    chips.replaceChildren(...search.where.map((test, i) => h('span', { class: 'chip' },
      h('button', { type: 'button', class: 'link', title: 'Change it', onclick: () => filter(i) }, testText(test)),
      iconButton('Remove the filter', 'close', () => change({ where: search.where.toSpliced(i, 1) })))));
    chips.classList.toggle('hidden', !search.where.length);
  }
  async function filter(at) {
    const test = await askCondition(info.fields, search.where[at]);
    if (test) change({ where: search.where.toSpliced(at ?? search.where.length, at === undefined ? 0 : 1, test) });
  }

  /** Shows the first page of the search, or the one that is told, and then counts the records. */
  async function restart(request = START) {
    const own = ++searchTurn;
    total = { count: 0, isExact: false };
    drawChips();
    await load(request);
    if (own === searchTurn && !total.isExact && !view.isOver) await countAll();
  }

  return {
    elements: [chips, grid, pager],
    filter: () => filter(),
    async start(name, newInfo, where = []) {
      // Without an index, `any` lets the board choose the quickest one.
      [table, info, search, page] = [name, newInfo, { index: null, any: true, reverse: false, where }, null];
      grid.replaceChildren();
      label.textContent = '';
      await restart();
    },
    /** Something may have changed: the same page is read again. */
    async refresh(name, newInfo) {
      const isOther = name !== table || JSON.stringify(newInfo.fields) !== JSON.stringify(info.fields) || JSON.stringify(newInfo.indexes) !== JSON.stringify(info.indexes);
      if (isOther || !page) return this.start(name, newInfo);
      const { request } = page;
      info = newInfo;
      if (!request.isLast) return restart(request);
      // Where it starts depends on how many there are now.
      ++searchTurn;
      total = { count: 0, isExact: false };
      await countAll();
      await load(total.isExact && total.count ? lastPage() : START);
    },
  };
}
