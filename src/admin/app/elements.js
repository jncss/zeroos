/* ---------- Building the page ---------- */

const ICONS = {
  overview: 'M4 13h6V4H4zM14 20h6v-9h-6zM4 20h6v-3H4zM14 7h6V4h-6z',
  programs: 'M5 5h14v14H5zM9 9h6v6H9zM9 2v3M15 2v3M9 19v3M15 19v3M2 9h3M2 15h3M19 9h3M19 15h3',
  schedule: 'M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3.500 2',
  files: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z',
  file: 'M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5',
  wifi: 'M2.5 9a14 14 0 0 1 19 0M5.8 12.6a9 9 0 0 1 12.4 0M9 16.1a4.4 4.4 0 0 1 6 0M12 19.5h.01',
  network: 'M12 8.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM5 20.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM19 20.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM12 8.500V12M5 15.500V12h14v3.500',
  settings: 'M4 7h9M17 7h3M4 17h3M11 17h9M15 9.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5zM9 19.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5z',
  update: 'M12 16V4M7 9l5-5 5 5M4 16v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3',
  backup: 'M4 4h16v5H4zM5.500 9v11h13V9M10 13h4',
  console: 'M4 5h16v14H4zM7.500 9.500l2.500 2.500-2.500 2.500M12.500 14.500h4',
  logs: 'M4 6h16M4 12h16M4 18h10',
  full: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5',
  power: 'M12 3v9M6.600 6.600a8 8 0 1 0 10.800 0',
  restart: 'M20 11a8 8 0 1 0-2.300 6.300M20 5v6h-6',
  theme: 'M20 14.500A8 8 0 0 1 9.500 4a8 8 0 1 0 10.500 10.500z',
  leave: 'M9 4H6a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h3M15 8l4 4-4 4M19 12H9',
  play: 'M7 4.500v15l12-7.500z',
  stop: 'M6 6h12v12H6z',
  trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5',
  edit: 'M4 20h4L19 9l-4-4L4 16zM13 7l4 4',
  rename: 'M4 7V5h12v2M10 5v14M7.500 19h5M19 4v16',
  back: 'M9 14l-5-5 5-5M4 9h11a5 5 0 0 1 0 10h-4',
  move: 'M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM8 13h8M13 10l3 3-3 3',
  copy: 'M9 9h11v11H9zM15 9V4H4v11h5',
  download: 'M12 4v12M7 11l5 5 5-5M4 20h16',
  plus: 'M12 5v14M5 12h14',
  menu: 'M4 6h16M4 12h16M4 18h16',
  eye: 'M2 12s3.600-6.500 10-6.500S22 12 22 12s-3.600 6.500-10 6.500S2 12 2 12zM12 14.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5z',
  lock: 'M6 11h12v9H6zM8.500 11V8a3.500 3.500 0 0 1 7 0v3',
  cpu: 'M6 6h12v12H6zM10 10h4v4h-4zM9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3',
  memory: 'M3 8h18v8H3zM7 16v3M12 16v3M17 16v3M7 11v2M12 11v2M17 11v2',
  heat: 'M14 14.500V5a2 2 0 0 0-4 0v9.500a4 4 0 1 0 4 0zM12 10v7',
  card: 'M7 3h7l5 5v13H7a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2zM10 6v3M13 6v3',
  search: 'M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4',
  close: 'M6 6l12 12M18 6L6 18',
  first: 'M17 6l-6 6 6 6M7 6v12',
  previous: 'M15 6l-6 6 6 6',
  next: 'M9 6l6 6-6 6',
  last: 'M7 6l6 6-6 6M17 6v12',
  link: 'M10 14a4 4 0 0 0 6 0l3-3a4.200 4.200 0 0 0-6-6l-1 1M14 10a4 4 0 0 0-6 0l-3 3a4.200 4.200 0 0 0 6 6l1-1',
  up: 'M12 19V6M6 11l6-6 6 6',
  down: 'M12 5v13M6 13l6 6 6-6',
};

/** Creates an element. In `attributes`, those that start with `on` are functions. */
function h(tag, attributes = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value === null || value === undefined) continue;
    // These need the words.
    if (name.startsWith('aria-')) element.setAttribute(name, value);
    else if (value === false) continue;
    else if (name.startsWith('on')) element.addEventListener(name.slice(2), value);
    else if (name === 'value') element.value = value;
    else element.setAttribute(name, value === true ? '' : value);
  }
  element.append(...children.flat(Infinity).filter((child) => child !== null && child !== undefined && child !== false));
  return element;
}
/** Marks the chosen element of a list. */
function mark(element, isCurrent) {
  if (isCurrent) element.setAttribute('aria-current', 'true');
  else element.removeAttribute('aria-current');
}
function svg(tag, attributes, ...children) {
  const element = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  element.append(...children);
  return element;
}
const icon = (name) => svg('svg', { class: 'icon', viewBox: '0 0 24 24', 'aria-hidden': 'true' }, svg('path', { d: ICONS[name] }));

const sentence = (text) => text ? text[0].toUpperCase() + text.slice(1) : text;
const button = (text, name, onclick, kind = '') => h('button', { type: 'button', class: kind, onclick }, name && icon(name), text);
const iconButton = (title, name, onclick, kind = '') =>
  h('button', { type: 'button', class: `plain ${kind}`, title, 'aria-label': title, onclick }, icon(name));
const badge = (text, kind = '', hasDot = false) => h('span', { class: `badge ${kind}` }, hasDot && h('i', { class: 'dot' }), text);
const card = (title, actions, ...content) =>
  h('section', { class: 'card' }, title && h('header', {}, h('h2', { class: 'grow' }, title), actions), content);
const body = (...content) => h('div', { class: 'body' }, content);
const empty = (text) => h('p', { class: 'empty' }, text);
const pairs = (rows) => h('dl', {}, rows.map(([name, value]) => [h('dt', {}, name), h('dd', {}, value || '—')]));
const table = (heads, rows) => h('div', { class: 'scroll' }, h('table', {},
  h('thead', {}, h('tr', {}, heads.map((head) => {
    const [text, kind = ''] = [head].flat();
    return h('th', { class: kind }, text);
  }))), h('tbody', {}, rows)));

function bar(share, limits = [2, 2]) {
  const fill = h('i');
  const percent = Math.max(0, Math.min(1, share || 0));
  fill.style.width = `${percent * 100}%`;
  return h('div', { class: `bar ${percent >= limits[1] ? 'bad' : percent >= limits[0] ? 'warn' : ''}` }, fill);
}
function signalBars(dbm) {
  const level = dbm >= -55 ? 4 : dbm >= -67 ? 3 : dbm >= -78 ? 2 : 1;
  return h('span', { class: 'signal', title: `${dbm} dBm` }, [1, 2, 3, 4].map((n) => h('i', { class: n <= level ? 'on' : '' })));
}
/** `values` go from 0 to `max`. */
function chart(values, max = 1) {
  const WIDTH = 100, HEIGHT = 40, MAX = 60;
  const points = values.slice(-MAX).map((value, i, { length }) => {
    const x = WIDTH - (length - 1 - i) * WIDTH / (MAX - 1);
    return `${x.toFixed(2)},${(HEIGHT - 2 - Math.min(1, value / max) * (HEIGHT - 6)).toFixed(2)}`;
  });
  const picture = svg('svg', { class: 'chart', viewBox: `0 0 ${WIDTH} ${HEIGHT}`, preserveAspectRatio: 'none', 'aria-hidden': 'true' });
  if (points.length > 1) {
    const line = `M${points.join('L')}`;
    const start = points[0].split(',')[0];
    picture.append(svg('path', { class: 'fill', d: `${line}L${WIDTH},${HEIGHT}L${start},${HEIGHT}Z` }), svg('path', { class: 'line', d: line }));
  }
  return picture;
}

function size(bytes) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let unit = 0;
  while (bytes >= 1023.5 && unit < units.length - 1) { bytes /= 1024; unit++; } // it would be rounded to 1024
  return `${unit && bytes < 100 ? bytes.toFixed(1) : Math.round(bytes)} ${units[unit]}`;
}
function duration(seconds) {
  seconds = Math.floor(seconds);
  const parts = [[86400, 'd'], [3600, 'h'], [60, 'min'], [1, 's']];
  const first = parts.findIndex(([unit]) => seconds >= unit);
  if (first < 0) return '0 s';
  return parts.slice(first, first + 2).map(([unit, name], i) => {
    const count = Math.floor((i ? seconds % parts[first][0] : seconds) / unit);
    return i && !count ? '' : `${count} ${name}`;
  }).join(' ').trim();
}
const plural = (count, what) => `${count} ${what}${count === 1 ? '' : 's'}`;
const percent = (share) => `${Math.round(share * 100)}%`;
