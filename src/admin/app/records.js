/* ---------- The records of a database ---------- */

/** Asks the board for something of the database in a file. */
const askDatabase = async (path, action, request = {}) =>
  JSON.parse(decoder.decode(await board.ask(action, [path], utf8(JSON.stringify(request)))));

const TESTS = {
  contains: 'contains', starts: 'starts with', equal: 'is', different: 'is not', less: 'less than', 'up-to': 'up to', more: 'more than', from: 'from', null: 'is empty (null)', 'not-null': 'is not empty (null)',
};
function testsOf({ kind, nullable }) {
  const compared = { text: ['contains', 'starts', 'equal', 'different', 'from', 'up-to'], bytes: ['equal', 'different'], bool: ['equal'] };
  return [...(compared[kind] ?? ['equal', 'different', 'less', 'up-to', 'more', 'from']), ...(nullable ? ['null', 'not-null'] : [])];
}
const hasValue = (test) => !test.endsWith('null');
const testText = ({ field, test, shown }) => `${field} ${TESTS[test]}${hasValue(test) ? ` ${shown}` : ''}`;

/** Asks for a condition that the records have to fulfil, or returns nothing. */
async function askCondition(fields, old) {
  const chooser = (options, value) => {
    const element = h('select', {}, options.map(([key, text]) => h('option', { value: key }, text)));
    if (value !== undefined) element.value = value;
    return element;
  };
  const field = chooser(fields.map(({ name }, i) => [i, name]), old && fields.findIndex(({ name }) => name === old.field));
  const holder = h('div', { class: 'form' });
  let test, input;
  const drawInput = () => {
    const chosen = fields[field.value];
    input = hasValue(test.value) ? valueInput(chosen, old?.shown ?? '', chosen.kind === 'bool' ? {} : { rows: 1 }) : null;
    holder.replaceChildren(h('label', { class: 'field' }, 'Condition', test), ...(input ? [h('label', { class: 'field' }, 'Value', input.element, chosen.time && h('span', { class: 'hint' }, 'In universal time (UTC)'))] : []));
  };
  const drawTests = () => {
    const names = testsOf(fields[field.value]);
    test = chooser(names.map((name) => [name, TESTS[name]]), old && names.includes(old.test) ? old.test : names[0]);
    test.addEventListener('change', drawInput);
    drawInput();
  };
  field.addEventListener('change', () => { old = null; drawTests(); });
  drawTests();
  return dialog({
    title: 'Show only some records', accept: 'Show', content: [h('label', { class: 'field' }, 'Field', field), holder],
    onsubmit() {
      const { name, kind } = fields[field.value];
      const value = input ? input.read() : '';
      if (['contains', 'starts'].includes(test.value) && !value) throw new Error('Write what to look for');
      return { field: name, test: test.value, value, shown: input && (kind === 'bytes' ? `0x${value}` : input.written.trim()) };
    },
  });
}

/** Where a field of a record is seen and changed. Without a value, not even null, nothing has been written yet. */
function fieldEditor(field, value, { isNew, isKey }) {
  const start = !value ? '' : valueText(field, value.text);
  const fixed = field.serial && isNew ? 'the database gives the number'
    : !isNew && isKey ? 'the key does not change'
    : value?.size ? `too long to be changed here: only the start of its ${size(value.size)} is shown`
    : !canBeWritten(start) ? 'it has characters that cannot be written here' : '';
  const hint = [kindName(field), field.time && 'UTC', fixed].filter(Boolean).join(' · ');
  const input = valueInput(field, start, { disabled: Boolean(fixed), 'aria-label': field.name });
  const none = field.nullable && !fixed && h('input', { type: 'checkbox' });
  const update = () => { input.element.disabled = Boolean(fixed) || none.checked; };
  if (none) {
    none.checked = value === null;
    none.addEventListener('change', () => { update(); if (!none.checked) input.element.focus(); });
    update();
  }
  const first = input.written, wasNull = value === null;
  return {
    isFixed: Boolean(fixed),
    element: h('div', { class: 'field' }, h('div', { class: 'row' }, h('label', { class: 'grow' }, field.name, ' ', h('span', { class: 'hint' }, hint)),
      none && h('label', { class: 'row hint' }, none, 'null')), fixed && wasNull && !isNew ? h('span', { class: 'muted' }, 'null') : input.element),
    get isChanged() { return !fixed && (none && none.checked !== wasNull || !(none && none.checked) && input.written !== first); },
    read: () => none && none.checked ? null : input.read(),
  };
}

/**
 * Shows a record, which can be changed, or a new one without a key. `place` has the path of the database, the
 * table, what it is like, and what to do afterwards: `done`, with the key, and `go`, to see others.
 */
async function openRecord(place, key, isCopy = false) {
  const { path, table, info } = place;
  const isNew = !key || isCopy;
  const keys = new Set(info.key.map(({ name }) => name));
  const record = key ? await askDatabase(path, 'db-record', { table, key }) : {
    referring: [], values: info.fields.map((field) => field.nullable || field.serial ? null : undefined),
  };
  const editors = info.fields.map((field, i) => fieldEditor(field, record.values[i], { isNew, isKey: keys.has(field.name) }));
  const isReadOnly = editors.every(({ isFixed }) => isFixed) && !isNew;
  let next = null;
  const leave = (action) => (event) => { next = action; event.currentTarget.closest('dialog').close(); };
  const names = info.key.map(({ name }) => valueText(info.fields.find((field) => field.name === name), record.values[info.fields.findIndex((field) => field.name === name)]?.text ?? '0')).join(', ');

  const remove = async () => {
    const lost = record.referring.filter(({ cascade, count }) => cascade && count).map(({ table: other, count, exact }) => `${count}${exact ? '' : ' or more'} of ${other}`);
    const text = lost.length ? `Those that refer to it are removed too: ${lost.join(', ')}. It cannot be undone.` : 'It cannot be undone.';
    if (!await ask(`Remove the record ${names}?`, text, 'Remove', 'danger')) return;
    if (await attempt(() => askDatabase(path, 'db-remove', { table, key, version: record.version }), 'Record removed')) await place.done(null);
  };
  const links = isNew ? [] : [
    ...info.fields.flatMap((field, i) => field.refers && record.values[i] ? [button(`${field.name}: see it in ${field.refers}`, null, leave(() => place.go(field.refers, (other) => [
      { field: other.key[0].name, test: 'equal', value: record.values[i].text, shown: valueText(field, record.values[i].text) }])))] : []),
    ...record.referring.filter(({ count }) => count).map(({ table: other, field, count, exact }) => button(`${count}${exact ? '' : '+'} in ${other} (${field})`, null, leave(() => {
      const at = info.fields.findIndex(({ name }) => name === info.key[0].name);
      return place.go(other, () => [{ field, test: 'equal', value: record.values[at].text, shown: names }]);
    }))),
  ];
  const saved = await dialog({
    title: isNew ? `New record in ${table}` : `${table}: ${names}`, isWide: true, accept: isReadOnly ? 'Close' : isNew ? 'Add' : 'Save',
    content: [
      !isNew && h('div', { class: 'row' }, button('Copy', 'copy', leave(() => openRecord(place, key, true))), button('Remove', 'trash', leave(remove), 'danger')),
      h('div', { class: 'record' }, editors.map(({ element }) => element)),
      links.length > 0 && h('div', { class: 'links' }, h('span', { class: 'muted' }, 'Related records'), links),
    ].filter(Boolean),
    async onsubmit() {
      const values = {};
      info.fields.forEach(({ name }, i) => {
        // A copy has in the board what has not been touched.
        if (isNew && !key ? !editors[i].isFixed : editors[i].isChanged) values[name] = editors[i].read();
      });
      if (!isNew && !Object.keys(values).length) return null;
      const request = { table, values, ...(isNew && { new: true }), ...(key && { key, version: record.version }) };
      return askDatabase(path, 'db-save', request);
    },
  });
  if (next) return void await attempt(next);
  if (!saved?.key) return;
  toast(isNew ? 'Record added' : 'Record saved');
  await place.done(saved.key);
}
