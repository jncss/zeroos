/* ---------- The page itself ---------- */

let view = null;
let shell = null;

function closeView() {
  for (const timer of view?.timers ?? []) clearInterval(timer);
  if (view) view.isOver = true;
}

function show() {
  if (!board.session) return;
  if (!shell) buildShell();
  closeView();
  const [name, ...rest] = decodeURIComponent(location.hash.slice(1)).split('/');
  const chosen = VIEWS[name] ? name : 'overview';
  const { title, build } = VIEWS[chosen];
  const main = h('main', {}), actions = h('div', { class: 'actions' }), subtitle = h('p', { class: 'muted' });
  main.append(
    h('div', { class: 'top' }, h('button', { class: 'menu plain', type: 'button', 'aria-label': 'Menu', onclick: (event) => { event.stopPropagation(); shell.side.classList.toggle('open'); } }, icon('menu')),
      h('div', {}, h('h1', {}, title), subtitle), actions),
    h('div', { class: 'banner bad hidden', id: 'offline' }, 'The board does not answer. Trying again…'),
    h('div', { class: 'banner hidden', id: 'trial' }));
  const own = view = {
    main, actions, timers: [], isOver: false, onstatus: null,
    subtitle: (text) => { subtitle.textContent = text; },
    /** Runs something for the view, which may be over when it ends. */
    load: (action) => action().catch((error) => own.isOver || report(error)),
    every(ms, action) {
      let isRunning = false;
      const run = async () => {
        if (isRunning || own.isOver || board.isLeaving || document.hidden) return;
        isRunning = true;
        try { await action(); } catch (error) { if (!own.isOver) report(error, true); } finally { isRunning = false; }
      };
      own.timers.push(setInterval(run, ms));
      run();
    },
  };
  for (const [other, link] of shell.links) mark(link, other === (VIEWS[chosen].parent ?? chosen));
  shell.side.classList.remove('open');
  shell.holder.replaceChildren(main);
  document.title = `${title} · ZeroOS`;
  build(own, rest.length ? `/${rest.join('/')}`.replace(/\/$/, '') : undefined);
  own.every(2000, async () => {
    await refreshStatus();
    document.getElementById('offline')?.classList.add('hidden');
    if (own.isOver) return;
    showTrial();
    own.onstatus?.();
  });
}

/** `isRepeated`: it will be tried again soon. */
function report(error, isRepeated = false) {
  if (board.isLeaving) return;
  if (error.kind === 'signed-out' || error.kind === 'rejected') return showLogin(explain(error));
  if (error.kind === 'offline') return void document.getElementById('offline')?.classList.remove('hidden');
  if (!isRepeated) toast(explain(error), 'bad');
  else console.warn(error);
}

/** If somebody else is trying something out, or this page has moved. */
function showTrial() {
  const banner = document.getElementById('trial');
  if (!banner) return;
  const { active, subject, seconds } = status.trial;
  banner.classList.toggle('hidden', !active);
  if (active) {
    banner.replaceChildren(h('span', { class: 'grow' }, `The new ${subject} on trial: the board goes back to the previous one in ${duration(seconds)}.`),
      button('Keep', null, () => attempt(async () => { await board.json('confirm'); await refreshStatus(); showTrial(); }, `The new ${subject} ${subject === 'settings' ? 'are' : 'is'} now the usual one`), 'primary'));
  }
}

function buildShell() {
  const links = new Map(Object.entries(VIEWS).filter(([, { parent }]) => !parent).map(([name, { title, icon: picture }]) => [name, h('a', { href: `#${name}` }, icon(picture), title)]));
  const side = h('aside', { class: 'side' }, h('div', { class: 'brand' }, h('img', { src: '/icon.svg', alt: '' }), 'ZeroOS'), h('nav', {}, [...links.values()]),
    h('footer', {}, button('Theme', 'theme', () => setTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark')),
      button('Restart', 'restart', restartBoard), button('Turn off', 'power', powerOff),
      button('Sign out', 'leave', async () => { await board.ask('logout').catch(() => {}); showLogin(); })));
  const holder = h('div', {});
  holder.addEventListener('click', () => side.classList.remove('open'));
  shell = { side, holder, links };
  document.getElementById('app').replaceChildren(h('div', { class: 'shell' }, side, holder));
}

function showLogin(message = '') {
  closeView();
  view = shell = null;
  board.forget();
  document.title = 'ZeroOS';
  const user = h('input', { name: 'username', autocomplete: 'username', required: true, autocapitalize: 'none', spellcheck: 'false' });
  const password = h('input', { name: 'password', type: 'password', autocomplete: 'current-password', required: true });
  const problem = h('p', { class: `banner bad ${message ? '' : 'hidden'}` }, message);
  const enter = h('button', { class: 'primary', type: 'submit' }, 'Sign in');
  document.getElementById('app').replaceChildren(h('div', { class: 'login' }, h('form', {
    async onsubmit(event) {
      event.preventDefault();
      enter.disabled = true;
      enter.replaceChildren(h('span', { class: 'spinner' }), 'Signing in…');
      try {
        await board.signInWith(user.value.trim(), password.value);
        show();
      } catch (error) {
        problem.textContent = explain(error);
        problem.classList.remove('hidden');
        enter.disabled = false;
        enter.replaceChildren('Sign in');
        password.select();
      }
    },
  }, h('header', {}, h('img', { src: '/icon.svg', alt: '' }), h('h1', {}, 'ZeroOS'), h('p', { class: 'muted' }, 'Manage your board')),
    h('label', { class: 'field' }, 'User', user), h('label', { class: 'field' }, 'Password', password), problem, enter)));
  user.focus();
}

function setTheme(theme) {
  document.documentElement.dataset.theme = theme;
  localStorage.setItem('theme', theme);
}

document.documentElement.dataset.theme = localStorage.getItem('theme') ?? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light');
window.addEventListener('hashchange', show);
(async () => {
  const saved = sessionStorage.getItem('identity');
  if (!saved) return showLogin();
  try {
    await board.signIn(JSON.parse(saved));
    show();
  } catch (error) {
    showLogin(error.kind === 'rejected' ? '' : explain(error));
  }
})();
