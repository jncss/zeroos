function settings(view) {
  view.subtitle('settings.txt, on the microSD card');
  const holder = h('div', {});
  let old = null, text = '', isRaw = false;
  const inputs = new Map();
  const collect = () => {
    if (isRaw) { text = holder.querySelector('textarea').value; return; }
    for (const [field, input] of inputs) {
      const value = input.value.trim();
      const before = getSetting(text, field.name);
      // An empty line means something only in some of them.
      if (value || field.canBeEmpty && before !== null) text = setSetting(text, field.name, value);
      else if (before) text = setSetting(text, field.name, null);
    }
  };
  const draw = () => {
    inputs.clear();
    if (isRaw) {
      const area = h('textarea', { rows: 28, spellcheck: 'false', 'aria-label': 'settings.txt' });
      area.value = text;
      holder.replaceChildren(h('section', { class: 'card' }, body(h('p', { class: 'muted' }, 'It has the passwords and the key: be careful with who sees the screen.'), h('br'), area)));
      return;
    }
    const onsubmit = (event) => { event.preventDefault(); saving.click(); };
    holder.replaceChildren(h('div', { class: 'grid' }, SETTINGS.map(({ title, note, fields }) => card(title, note && h('span', { class: 'muted small' }, note), body(h('form', { class: 'form', novalidate: true, onsubmit }, fields.map((field) => {
      const input = h('input', { type: field.isSecret ? 'password' : 'text', value: getSetting(text, field.name) ?? '', autocomplete: field.isSecret ? 'new-password' : 'off', spellcheck: 'false' });
      inputs.set(field, input);
      const eye = field.isSecret && iconButton('Show or hide', 'eye', () => { input.type = input.type === 'password' ? 'text' : 'password'; });
      const isAll = field.name === 'programs.startup' && getSetting(text, field.name) === null;
      return h('label', { class: 'field' }, field.label, eye ? h('span', { class: 'secret' }, input, eye) : input,
        field.hint && h('span', { class: 'hint' }, isAll ? 'Not chosen: all of them start.' : field.hint));
    })))))));
  };
  const tab = (name, raw) => h('button', { type: 'button', role: 'tab', 'aria-selected': raw === isRaw, onclick(event) {
    if (old === null || isRaw === raw) return;
    collect();
    isRaw = raw;
    for (const other of event.currentTarget.parentElement.children) other.setAttribute('aria-selected', other === event.currentTarget);
    draw();
  } }, name);
  const saving = button('Save', null, () => attempt(async () => {
    if (old === null) return;
    collect();
    saving.disabled = true;
    try { if (await saveSettings(old, text)) load(); } finally { saving.disabled = false; }
  }), 'primary');
  const load = () => attempt(async () => { old = text = decoder.decode(await board.ask('settings')); draw(); });
  view.actions.append(h('div', { class: 'tabs', role: 'tablist' }, tab('Form', false), tab('Text', true)), saving);
  view.main.append(holder);
  load();
}
