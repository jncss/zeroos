/* ---------- What is done at certain times ---------- */

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const WEEKDAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const ACTIONS = { start: 'Start a program', stop: 'Stop a program', restart: 'Restart a program', wake: 'Turn on a computer', reboot: 'Restart the board' };
/** Those that `readWhen` finds in an expression, and that can be chosen without knowing how to write it. */
const REPEATS = { minutes: 'Every few minutes', hours: 'Every few hours', day: 'Every day', week: 'On some days of the week', month: 'Once a month', other: 'Other (cron expression)' };
const MINUTE_STEPS = [1, 2, 5, 10, 15, 20, 30], HOUR_STEPS = [1, 2, 3, 4, 6, 8, 12];
const CRONTAB_START = '# minute hour day month weekday  start|stop|restart|wake|reboot [program or computer] [arguments]\n';

const two = (number) => String(number).padStart(2, '0');
const inWords = (words) => words.length > 1 ? `${words.slice(0, -1).join(', ')} and ${words.at(-1)}` : words.join('');
/** `seconds` are those that the clocks around the board show. */
function moment(seconds, now) {
  const date = new Date(seconds * 1000), day = Math.floor(seconds / 86400) - Math.floor(now / 86400);
  const name = { '-1': 'Yesterday', 0: 'Today', 1: 'Tomorrow' }[day]
    ?? `${WEEKDAYS[date.getUTCDay()].slice(0, 3)} ${date.getUTCDate()} ${MONTHS[date.getUTCMonth()].slice(0, 3)}${Math.abs(day) < 300 ? '' : ` ${date.getUTCFullYear()}`}`;
  return `${name}, ${two(date.getUTCHours())}:${two(date.getUTCMinutes())}`;
}
/** Finds out which of the usual repetitions an expression is. */
function readWhen(expression) {
  const names = { '@hourly': '0 * * * *', '@daily': '0 0 * * *', '@midnight': '0 0 * * *', '@weekly': '0 0 * * 0', '@monthly': '0 0 1 * *' };
  const [minute, hour, day, month, weekday] = (names[expression.toLowerCase()] ?? expression).toLowerCase().split(/\s+/);
  const other = { repeat: 'other', expression };
  const step = (field, steps) => field === '*' ? 1 : steps.find((step) => field === `*/${step}`);
  const isNumber = (field) => /^\d{1,2}$/.test(field ?? '');
  if (month !== '*') return other;
  if (hour === '*' && day === '*' && weekday === '*' && step(minute, MINUTE_STEPS)) return { repeat: 'minutes', step: step(minute, MINUTE_STEPS) };
  if (!isNumber(minute)) return other;
  if (day === '*' && weekday === '*' && step(hour, HOUR_STEPS)) return { repeat: 'hours', step: step(hour, HOUR_STEPS), minute: Number(minute) };
  if (!isNumber(hour)) return other;
  const time = `${two(hour)}:${two(minute)}`;
  if (weekday === '*') return day === '*' ? { repeat: 'day', time } : isNumber(day) ? { repeat: 'month', day: Number(day), time } : other;
  if (day !== '*') return other;
  const days = new Set();
  for (const part of weekday.split(',')) {
    const [first, last = first] = part.split('-').map((name) => /^[0-7]$/.test(name) ? Number(name) : WEEKDAYS.findIndex((day) => day.slice(0, 3).toLowerCase() === name));
    if (!(first >= 0 && last >= first)) return other;
    for (let day = first; day <= last; day++) days.add(day % 7);
  }
  return { repeat: 'week', days: [...days], time };
}
/** The other way round. */
function writeWhen({ repeat, step, minute, time, day, days, expression }) {
  const [hours, minutes] = (time ?? '0:0').split(':').map(Number);
  const every = step === 1 ? '*' : `*/${step}`;
  switch (repeat) {
    case 'minutes': return `${every} * * * *`;
    case 'hours': return `${minute} ${every} * * *`;
    case 'day': return `${minutes} ${hours} * * *`;
    case 'week': {
      const list = [...days].sort((a, b) => a - b).join(',');
      return `${minutes} ${hours} * * ${list === '1,2,3,4,5' ? '1-5' : list}`;
    }
    case 'month': return `${minutes} ${hours} ${day} * *`;
    default: return expression.trim().replace(/\s+/g, ' ');
  }
}
/** In plain words, or as it is if it is not a usual one. */
function describeWhen(expression) {
  const { repeat, step, minute, time, day, days } = readWhen(expression);
  switch (repeat) {
    case 'minutes': return step === 1 ? 'Every minute' : `Every ${step} minutes`;
    case 'hours': return `${step === 1 ? 'Every hour' : `Every ${step} hours`}, at minute ${minute}`;
    case 'day': return `Every day at ${time}`;
    case 'week': {
      const list = [...days].sort((a, b) => (a + 6) % 7 - (b + 6) % 7);
      if (list.length === 7) return `Every day at ${time}`;
      return `${list.join() === '1,2,3,4,5' ? 'Monday to Friday' : inWords(list.map((day) => WEEKDAYS[day]))} at ${time}`;
    }
    case 'month': return `Day ${day} of each month at ${time}`;
    default: return expression;
  }
}

function schedule(view) {
  view.subtitle('What the board does by itself at certain times');
  const holder = h('div', { class: 'stack' });
  let cron = null, isRaw = false, names = [], computers = [];

  const save = async (text) => { await board.ask('save-cron', [], utf8(text)); };
  /** Changes a line of the file, or adds it. Without `line`, it is removed. */
  const change = async (job, line) => {
    const { text } = await board.json('cron');
    const lines = (text || CRONTAB_START).split('\n');
    if (job) {
      if (lines[job.number - 1] !== cron.text.split('\n')[job.number - 1]) throw new Error('The jobs have changed meanwhile: try again');
      if (line === undefined) lines.splice(job.number - 1, 1);
      else lines[job.number - 1] = line;
    } else {
      while (lines.length && !lines.at(-1).trim()) lines.pop();
      lines.push(line, '');
    }
    await save(lines.join('\n'));
  };
  const act = (action, done) => attempt(async () => { try { await action(); } finally { if (!isRaw) await refresh(); } }, done);

  const isNamed = (name) => (other) => other.toLowerCase() === name.toLowerCase();
  const edit = async (job) => {
    computers = await computerNames();
    const select = (options, value) => {
      const element = h('select', {}, options.map(([key, text]) => h('option', { value: key }, text)));
      element.value = value;
      return element;
    };
    const field = (label, input, hint) => h('label', { class: 'field' }, label, input, hint && h('span', { class: 'hint' }, hint));
    const old = job && !job.error ? job : null;
    const when = { step: 1, minute: 0, time: '08:00', day: 1, days: [1, 2, 3, 4, 5], ...(old ? readWhen(old.when) : { repeat: 'day' }) };
    const programs = [...new Set([...names, old?.program].filter(Boolean))];
    const repeat = select(Object.entries(REPEATS), when.repeat);
    const minuteStep = select(MINUTE_STEPS.map((step) => [step, step === 1 ? 'minute' : `${step} minutes`]), when.repeat === 'minutes' ? when.step : 5);
    const hourStep = select(HOUR_STEPS.map((step) => [step, step === 1 ? 'hour' : `${step} hours`]), when.repeat === 'hours' ? when.step : 1);
    const minute = h('input', { type: 'number', min: 0, max: 59, required: true, value: when.minute });
    const time = h('input', { type: 'time', required: true, value: when.time });
    const day = h('input', { type: 'number', min: 1, max: 31, required: true, value: when.day });
    const days = [1, 2, 3, 4, 5, 6, 0].map((day) => {
      const box = h('input', { type: 'checkbox', value: day });
      box.checked = when.days.includes(day);
      return h('label', { title: WEEKDAYS[day] }, box, h('span', {}, WEEKDAYS[day].slice(0, 3)));
    });
    const expression = h('input', { class: 'mono', required: true, autocomplete: 'off', spellcheck: 'false', value: old?.when ?? '0 8 * * *' });
    const action = select(Object.entries(ACTIONS), old?.action ?? (programs.length ? 'start' : 'reboot'));
    const program = select(programs.map((name) => [name, name]), old?.program || programs[0]);
    const chosen = old?.action === 'wake' ? old.arguments : null;
    const known = chosen && !computers.some(isNamed(chosen)) ? [...computers, chosen] : computers;
    const computer = select(known.map((name) => [name, name]), chosen ? known.find(isNamed(chosen)) : known[0]);
    const args = h('input', { autocomplete: 'off', spellcheck: 'false', value: old?.program ? old.arguments : '' });
    const preview = h('p', { class: 'preview small' });
    const result = () => writeWhen({
      repeat: repeat.value, step: Number(repeat.value === 'minutes' ? minuteStep.value : hourStep.value), minute: Number(minute.value), time: time.value,
      day: Number(day.value), days: days.map((label) => label.firstChild).filter((box) => box.checked).map((box) => Number(box.value)), expression: expression.value,
    });
    const dayField = h('div', { class: 'field' }, 'Days', h('div', { class: 'days' }, days));
    const timeField = field('At', time);
    const fields = {
      minutes: [field('Every', minuteStep)], hours: [field('Every', hourStep), field('At minute', minute)], day: [timeField], week: [dayField, timeField],
      month: [field('Day of the month', day, 'Months without that day are skipped.'), timeField],
      other: [field('Expression', expression, 'Minute, hour, day, month and weekday, as in Linux: */15 8-20 * * mon-fri')],
    };
    const whenFields = h('div', { class: 'form' }), whatFields = h('div', { class: 'form' });
    let count = 0;
    const check = async () => {
      const own = ++count;
      const show = (text, isBad = false) => { if (own === count) { preview.textContent = text; preview.classList.toggle('bad', isBad); } };
      if (repeat.value === 'week' && !days.some((label) => label.firstChild.checked)) return show('Choose some day.', true);
      await sleep(250);
      if (own !== count || !preview.isConnected) return;
      try {
        const times = await board.json('cron-times', result());
        const { now } = cron;
        show(times.length ? `Next: ${times.map((time) => moment(time, now)).join(' · ')}` : 'The board does not know the time yet.');
      } catch (error) { show(sentence(explain(error)), true); }
    };
    const draw = () => {
      // What had been chosen is where to start from to write it by hand.
      whenFields.replaceChildren(...fields[repeat.value]);
      const isProgram = !['reboot', 'wake'].includes(action.value);
      whatFields.replaceChildren(...[action.value === 'wake' && field('Computer', computer, 'Those of “Wake”, in “Network”.'), isProgram && field('Program', program), isProgram && action.value !== 'stop' && field('Arguments', args, 'Optional: a text for the program.')].filter(Boolean));
      check();
    };
    let lastRepeat = repeat.value;
    repeat.addEventListener('change', () => {
      const now = repeat.value;
      if (now === 'other') { repeat.value = lastRepeat; const text = result(); repeat.value = now; expression.value = text; }
      lastRepeat = now;
      draw();
    });
    action.addEventListener('change', draw);
    whenFields.addEventListener('input', check);
    const answer = dialog({
      title: job ? 'Edit the job' : 'New job', accept: job ? 'Save' : 'Add', content: [field('When', repeat), whenFields, preview, field('What', action), whatFields],
      onsubmit: async () => {
        if (repeat.value === 'week' && !days.some((label) => label.firstChild.checked)) throw new Error('Choose some day.');
        const isWake = action.value === 'wake', isProgram = !isWake && action.value !== 'reboot';
        if (isProgram && !program.value) throw new Error('There are no programs on the card.');
        if (isWake && !computer.value) throw new Error('There are no computers yet: add them in “Network”, in “Wake”.');
        const words = [action.value, isProgram && program.value, isWake && computer.value, ['start', 'restart'].includes(action.value) && args.value.trim()];
        await change(job, `${old && !old.on ? '# ' : ''}${result()}  ${words.filter(Boolean).join(' ')}`);
      },
    });
    draw();
    if (await answer) { toast(job ? 'Job saved' : 'Job added'); view.load(refresh); }
  };

  const outcome = ({ last }) => !last ? '—' : [last.time === null ? 'Done' : moment(last.time, cron.now), last.error && h('div', {}, badge(last.error, 'warn'))];
  const draw = () => {
    if (isRaw) return;
    const { jobs, now } = cron;
    const add = button('Add job', 'plus', () => attempt(() => edit(null)), 'primary');
    const whatOf = (job) => job.program ? `${sentence(job.action)} ${job.program}` : job.action === 'wake' ? `Turn on ${job.arguments}` : ACTIONS.reboot;
    const nextOf = (job) => !job.on ? 'Switched off' : job.next === null ? '—' : moment(job.next, now);
    holder.replaceChildren(...[now === null && h('div', { class: 'banner' }, 'The board does not know the time yet: nothing is done until the network tells it.'),
      h('section', { class: 'card' }, !jobs.length ? h('div', { class: 'empty' }, h('p', {}, 'There is nothing to do yet. A job starts or stops a program, turns on a computer or restarts the board, at the times that you choose.'), h('br'), add)
      : table([['', 'check'], 'When', ['What', 'wide-only'], ['Next time', 'wide-only'], ['Last time', 'wide-only'], ''], jobs.map((job) => h('tr', { class: job.on ? '' : 'off' },
        h('td', { class: 'check' }, h('button', { class: 'switch', type: 'button', role: 'switch', 'aria-checked': job.on, 'aria-label': `${job.line}: switched on`, disabled: Boolean(job.error), onclick: () => act(() => change(job, `${job.on ? '# ' : ''}${job.line}`)) })),
        job.error ? h('td', { colspan: 4 }, h('div', { class: 'mono' }, job.line), h('div', { class: 'wrong small' }, `Line ${job.number}: ${job.error}`)) : [
          h('td', {}, h('span', { class: 'name' }, describeWhen(job.when)), describeWhen(job.when) !== job.when && h('div', { class: 'muted mono wide-only' }, job.when),
            h('div', { class: 'narrow-only' }, whatOf(job)), h('div', { class: 'muted small narrow-only' }, nextOf(job))),
          h('td', { class: 'wide-only' }, h('span', { class: 'name' }, whatOf(job)), job.program && job.arguments && h('div', { class: 'muted mono' }, job.arguments),
            job.action === 'wake' && !computers.some(isNamed(job.arguments)) && h('div', {}, badge('not in “Wake”', 'warn')),
            job.program && !names.some((name) => name.toLowerCase() === job.program.toLowerCase()) && h('div', {}, badge('not on the card', 'warn'))),
          h('td', { class: 'wide-only' }, nextOf(job)),
          h('td', { class: 'wide-only' }, outcome(job)),
        ],
        h('td', {}, h('div', { class: 'row end' }, !job.error && [
          iconButton('Do it now', 'play', () => job.action === 'reboot' ? restartBoard() : act(() => board.ask('run-job', [], utf8(job.line)), 'Done')),
          iconButton('Edit', 'edit', () => attempt(() => edit(job)))],
          iconButton('Remove', 'trash', async () => {
            if (await ask('Remove this job?', job.error ? job.line : `${describeWhen(job.when)}: ${job.line.slice(job.when.length).trim()}`, 'Remove', 'danger')) act(() => change(job), 'Job removed');
          }, 'danger'))))))),
    ].filter(Boolean));
  };
  const refresh = async () => {
    const [answer, programs] = await Promise.all([board.json('cron'), board.json('programs')]);
    // A name with spaces could not be told from its arguments.
    [cron, names] = [answer, programs.programs.map(({ name }) => name).filter((name) => !/\s/.test(name))];
    if (cron.jobs.some(({ action }) => action === 'wake')) computers = await computerNames();
    draw();
  };
  const drawText = () => {
    const area = h('textarea', { rows: 22, spellcheck: 'false', 'aria-label': 'crontab.txt' });
    area.value = cron.text || CRONTAB_START;
    holder.replaceChildren(h('section', { class: 'card' }, body(h('p', { class: 'muted' }, 'crontab.txt, on the microSD card. Each line has when (minute, hour, day, month and weekday, as in Linux) and what to do. With a # in front, it is switched off.'), h('br'), area)));
  };
  const saving = button('Save', null, () => attempt(async () => {
    saving.disabled = true;
    try { await save(holder.querySelector('textarea').value); await refresh(); } finally { saving.disabled = false; }
  }, 'Jobs saved'), 'primary');
  const adding = button('Add job', 'plus', () => cron && attempt(() => edit(null)), 'primary');
  const tab = (name, raw) => h('button', { type: 'button', role: 'tab', 'aria-selected': raw === isRaw, async onclick(event) {
    if (!cron || isRaw === raw) return;
    const tabs = event.currentTarget.parentElement.children;
    if (isRaw && holder.querySelector('textarea').value !== (cron.text || CRONTAB_START) && !await ask('Leave without saving?', 'What you have changed in the text is lost.', 'Leave', 'danger')) return;
    isRaw = raw;
    for (const other of tabs) other.setAttribute('aria-selected', String(other.textContent === name));
    saving.classList.toggle('hidden', !isRaw);
    adding.classList.toggle('hidden', isRaw);
    if (isRaw) drawText();
    else draw();
  } }, name);
  saving.classList.add('hidden');
  view.actions.append(h('div', { class: 'tabs', role: 'tablist' }, tab('Table', false), tab('Text', true)), adding, saving);
  view.main.append(holder);
  view.every(5000, async () => { if (!isRaw) await refresh(); });
}
