/* ---------- The structure of the tables ---------- */

// `change` asks the board for a change, and shows the table again. See src/admin/databases/structure.rs.

/** The types of a new field. Dates are whole numbers that are shown in another way. */
const TYPES = [{ kind: 'int' }, { kind: 'unsigned' }, { kind: 'float' }, { kind: 'text' }, { kind: 'int', time: true }, { kind: 'bool' }, { kind: 'bytes' }];

const chooser = (options, value, attributes = {}) => {
  const element = h('select', attributes, options.map(([key, text]) => h('option', { value: key }, text)));
  if (value !== undefined) element.value = value;
  return element;
};
const typeChooser = (start, others = []) => chooser([...others, ...TYPES.map((type, i) => [i, kindName(type)])], start, { 'aria-label': 'Type' });
const nameInput = (attributes = {}) => h('input', { required: true, autocomplete: 'off', spellcheck: 'false', ...attributes });
const checkbox = (text, hint) => {
  const input = h('input', { type: 'checkbox' });
  return { input, element: h('label', { class: 'field' }, h('span', { class: 'row' }, input, text), hint && h('span', { class: 'hint' }, hint)) };
};
/**
 * Some lines that are all alike, and a button to have another one. Each `make` gives its elements and how to `read` them,
 * and is told what those before have. So is `onchange`, with all of them.
 */
function lines(title, more, make, onchange = () => {}) {
  const list = h('div', { class: 'form lines' }), all = [];
  const read = () => all.map((line) => line.read());
  const tell = () => onchange(read());
  const add = () => {
    const line = make(read());
    // It is only seen if there is more than one line.
    const remove = iconButton('Remove it', 'close', () => { all.splice(all.indexOf(line), 1); element.remove(); tell(); });
    const element = h('div', { class: 'row' }, line.elements, remove);
    all.push(line);
    list.append(element);
    tell();
  };
  list.addEventListener('change', tell);
  add();
  return { element: h('div', { class: 'field' }, title, list, h('div', {}, button(more, 'plus', add))), read };
}

async function newTable(change) {
  const name = nameInput();
  const fields = lines('Key', 'Another field', ({ length }) => {
    const input = nameInput({ value: length ? '' : 'id', placeholder: 'Name', 'aria-label': 'Name of the field' });
    const type = typeChooser(length ? 3 : 'serial', [['serial', 'numbered by itself']]);
    return { elements: [input, type], read: () => ({ name: input.value.trim(), ...(type.value === 'serial' ? { kind: 'int', serial: true } : TYPES[type.value]) }) };
  });
  const isMade = await dialog({
    title: 'New table', accept: 'Create',
    content: [h('label', { class: 'field' }, 'Name', name), fields.element, h('p', { class: 'muted small' }, 'The key tells each record from the others, and cannot be changed later. The other fields are added afterwards.')],
    onsubmit: () => change({ change: 'create-table', table: name.value.trim(), fields: fields.read() }, name.value.trim()),
  });
  if (isMade) toast('Table created');
}

async function newField(change) {
  const name = nameInput(), type = typeChooser(3), holder = h('div', {});
  const nullable = checkbox('It can be null');
  let value;
  const draw = () => {
    const field = { name: 'Value', ...TYPES[type.value] };
    value = valueInput(field, '', field.kind === 'bool' ? {} : { rows: 1 });
    if (field.kind === 'bool') {
      value.element.prepend(h('option', { value: '' }, '—'));
      value.element.value = '';
    }
    holder.replaceChildren(h('label', { class: 'field' }, 'Value for the records that there are', value.element, h('span', { class: 'hint' }, `${field.time ? 'In universal time (UTC). ' : ''}Without one, it is null if it can be, or else ${{ text: 'empty', bytes: 'empty', bool: 'no' }[field.kind] ?? 0}`)));
  };
  type.addEventListener('change', draw);
  draw();
  const isAdded = await dialog({
    title: 'New field', accept: 'Add', content: [h('label', { class: 'field' }, 'Name', name), h('label', { class: 'field' }, 'Type', type), nullable.element, holder],
    onsubmit: () => change({ change: 'add-field', name: name.value.trim(), ...TYPES[type.value], nullable: nullable.input.checked, ...(value.written && { value: value.read() }) }),
  });
  if (isAdded) toast('Field added');
}

async function newIndex({ info }, change) {
  const name = nameInput();
  let proposed = '';
  const unique = checkbox('Without repeated values', 'Nulls can always be repeated');
  // The key already is an index: the other fields are suggested first.
  const isFirstInKey = ({ name }) => name === info.key[0].name;
  const suggested = [...info.fields.filter((field) => !isFirstInKey(field)), ...info.fields.filter(isFirstInKey)];
  const fields = lines('Fields', 'Another field', (before) => {
    const next = suggested.find(({ name }) => !before.some((other) => other.name === name)) ?? suggested[0];
    const field = chooser(info.fields.map(({ name }, i) => [i, name]), info.fields.indexOf(next), { 'aria-label': 'Field' });
    const descending = checkbox('largest first'), simplified = checkbox('ignoring case and accents');
    const isText = () => info.fields[field.value].kind === 'text';
    const draw = () => simplified.element.classList.toggle('hidden', !isText());
    field.addEventListener('change', draw);
    draw();
    return {
      elements: [h('div', { class: 'grow' }, field, h('div', { class: 'options' }, descending.element, simplified.element))],
      read: () => ({ name: info.fields[field.value].name, descending: descending.input.checked, simplified: isText() && simplified.input.checked }),
    };
  }, (chosen) => {
    // Unless another one has been written.
    if (name.value === proposed) name.value = proposed = chosen.map(({ name }) => name).join('_');
  });
  const isAdded = await dialog({
    title: 'New index', accept: 'Add', content: [fields.element, unique.element, h('label', { class: 'field' }, 'Name', name),
      h('p', { class: 'muted small' }, 'All the records are read to make it. Meanwhile, the programs that use the database wait.')],
    onsubmit: () => change({ change: 'add-index', name: name.value.trim(), unique: unique.input.checked, fields: fields.read() }),
  });
  if (isAdded) toast('Index added');
}

/** Which table a field refers to. */
async function changeReference({ info, tables }, field, change) {
  const target = chooser([['', 'nothing'], ...tables.map(({ name }) => [name, name])], field.refers);
  const cascade = checkbox('Remove these records with the one that they refer to', 'Otherwise, a record cannot be removed while others refer to it');
  cascade.input.checked = field.cascade;
  const isIndexed = [info.key, ...info.indexes.map(({ fields }) => fields)].some(([first]) => first.name === field.name && !first.simplified);
  const isChanged = await dialog({
    title: `What “${field.name}” refers to`, accept: 'Save',
    content: [h('label', { class: 'field' }, 'Table', target, h('span', { class: 'hint' }, `Its key must be of the same type: ${kindName(field)}. All the values must be there already`)), cascade.element,
      !isIndexed && h('p', { class: 'muted small' }, 'An index by this field is added too, as it is needed.')].filter(Boolean),
    onsubmit: () => change({ change: 'set-reference', field: field.name, refers: target.value, cascade: cascade.input.checked }),
  });
  if (isChanged) toast('Field changed');
}

/** What can be done with a whole table. */
function tableButtons({ table, tables }, change) {
  const count = tables.find(({ name }) => name === table);
  const records = count && `${plural(count.count, 'record')}${count.exact ? '' : ' or more'}`;
  const remove = async (title, text, accept, request, next, done) => {
    if (await ask(title, text, accept, 'danger')) await attempt(() => change(request, next), done);
  };
  return [
    button('Rename', 'rename', () => askText('Rename the table', 'New name', table, 'Rename', (name) => change({ change: 'rename-table', name }, name))),
    button('Empty', 'close', () => remove(`Remove all the records of ${table}?`, `It has ${records}. It cannot be undone.`, 'Empty', { change: 'clear-table' }, table, `${table} is empty`)),
    button('Remove', 'trash', () => remove(`Remove the table ${table}?`, `It has ${records}. It cannot be undone.`, 'Remove', { change: 'drop-table' }, null, `${table} has been removed`), 'danger'),
  ];
}

/** The fields and the indexes of a table, and what can be done with them. */
function structureOf(place, change) {
  const { info } = place;
  const isKey = (field) => info.key.some(({ name }) => name === field.name);
  const marksOf = (field) => [
    isKey(field) && 'key', field.serial && `numbered by itself, the last one is ${info.serial}`, field.nullable && 'can be null',
    field.refers && `refers to ${field.refers}${field.cascade ? ', and is removed with it' : ''}`].filter(Boolean).join(' · ');
  const orderText = (fields) => fields.map(({ name, descending, simplified }) => `${name}${descending ? ', largest first' : ''}${simplified ? ', ignoring case and accents' : ''}`).join(' + ');
  const remove = async (what, text, request, done) => {
    if (await ask(`Remove the ${what}?`, text, 'Remove', 'danger')) await attempt(() => change(request), done);
  };
  const fieldRow = (field) => {
    const { name } = field;
    const own = info.indexes.filter(({ fields }) => fields.length === 1 && fields[0].name === name).map((index) => index.name);
    return h('tr', {}, h('td', { class: 'name' }, name), h('td', {}, kindName(field)), h('td', {}, marksOf(field) || '—'), h('td', {}, h('div', { class: 'row end' },
      field.kind === 'int' && !field.serial && iconButton(field.time ? 'Show as numbers' : 'Show as dates', 'schedule', () => attempt(() => change({ change: 'set-time', field: name, time: !field.time }), 'Field changed')),
      iconButton('Refer to another table', 'link', () => attempt(() => changeReference(place, field, change))),
      iconButton('Rename', 'rename', () => askText('Rename the field', 'New name', name, 'Rename', (newName) => change({ change: 'rename-field', field: name, name: newName }))),
      !isKey(field) && iconButton('Remove', 'trash', () => remove(`field ${name}`, `Its values are lost in all the records${own.length ? `, and the index ${own.join(', ')} is removed too` : ''}. It cannot be undone.`, { change: 'drop-field', field: name }, `${name} has been removed`), 'danger'))));
  };
  const indexRow = ({ name, unique, fields }) => h('tr', {}, h('td', { class: 'name' }, name), h('td', {}, unique ? 'without repeated values' : 'normal'), h('td', {}, orderText(fields)), h('td', {}, h('div', { class: 'row end' },
    iconButton('Rename', 'rename', () => askText('Rename the index', 'New name', name, 'Rename', (newName) => change({ change: 'rename-index', index: name, name: newName }))),
    iconButton('Remove', 'trash', () => remove(`index ${name}`, 'The records stay as they are.', { change: 'drop-index', index: name }, `${name} has been removed`), 'danger'))));
  const part = (title, add, ...content) => h('div', { class: 'part' }, h('header', { class: 'row' }, h('h2', { class: 'grow' }, title), add), content);
  return [
    part('Fields', button('Add field', 'plus', () => newField(change)), table(['Name', 'Type', 'Details', ''], info.fields.map(fieldRow))),
    part('Indexes', button('Add index', 'plus', () => newIndex(place, change)), info.indexes.length ? table(['Name', 'Type', 'Fields', ''], info.indexes.map(indexRow)) : empty('It has no index: only its key')),
  ];
}
