const plural = (count, what) => `${count} ${what}${count === 1 ? '' : 's'}`;

/** Those that write in the log and are not programs. */
const SYSTEM_ORIGINS = {
  admin: 'Administration', card: 'microSD card', cron: 'Schedule', kernel: 'Fatal errors', log: 'Log', net: 'Network', programs: 'Programs, in general',
  screen: 'Screen', start: 'Start', time: 'Time', trial: 'Trials', update: 'Updates', wifi: 'Wi-Fi',
};
const LEVELS = { ERROR: 'bad', FATAL: 'bad', WARN: 'warn', detail: 'detail' };

/** Parts of a line of the log. Those of older versions have none, only the text. */
function logLine(line) {
  if (/^\d{4}-\d\d-\d\d$/.test(line)) return { day: line };
  const [, time, mark, origin, rest] = /^([ \d:.]{12}) (.{6}) ([^\s|]+)(.*)$/.exec(line) ?? [];
  if (!origin) return { text: line };
  const isProgram = /^ *\|/.test(rest);
  // The names fill 8 characters.
  const text = isProgram ? rest.replace(/^ *\| ?/, '') : rest.slice(Math.max(1, 9 - origin.length));
  // As on the screen: green, or yellow if something is not as it should be.
  const isReady = origin === 'start' && !isProgram && text.startsWith('ready in ');
  const ready = isReady && (/^ready in [\d.]+ s:/.test(text) ? 'good' : 'flawed');
  return { time, origin, isProgram, text, level: LEVELS[mark.trim()] || ready || '', label: mark.trim() };
}

/** A line as the page shows it. `wanted`: what is being looked for, in lower case. */
function logElement(line, wanted = '') {
  if (line.day) return h('div', { class: 'day' }, line.day);
  const at = wanted ? line.text.toLowerCase().indexOf(wanted) : -1;
  const content = at < 0 ? [line.text] : [line.text.slice(0, at), h('mark', {}, line.text.slice(at, at + wanted.length)), line.text.slice(at + wanted.length)];
  if (!line.origin) return h('div', { class: 'line plain' }, content);
  const label = { ERROR: 'error', FATAL: 'fatal', WARN: 'warning' }[line.label];
  return h('div', { class: `line ${line.isProgram ? 'program' : line.level}` }, h('span', { class: 'time' }, line.time), h('span', { class: 'origin', title: line.origin }, line.origin),
    h('span', { class: 'text' }, label && h('b', {}, label), content));
}

const isPressed = (element) => element.getAttribute('aria-pressed') === 'true';

/** A button that stays pressed. */
function toggle(text, onchange) {
  const element = button(text, null, () => { element.setAttribute('aria-pressed', !isPressed(element)); onchange(isPressed(element)); }, 'toggle');
  element.setAttribute('aria-pressed', 'false');
  return element;
}
