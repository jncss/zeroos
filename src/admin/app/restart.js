/* ---------- Restarting ---------- */

let cover = null;
function showCover(title, text, hasSpinner = true, ...more) {
  cover?.remove();
  cover = h('div', { class: 'cover', role: 'alert' }, h('div', {}, hasSpinner && h('div', { class: 'spinner' }), h('h1', {}, title), h('p', { class: 'muted' }, text), more));
  document.body.append(cover);
}
const hideCover = () => { cover?.remove(); cover = null; };

/** Waits until the board has started again, and signs in. */
async function waitForRestart(title, text, password = null) {
  const old = board.start, { identity } = board;
  showCover(title, text);
  board.isLeaving = true;
  try {
    for (;;) {
      await sleep(1000);
      const hello = await board.hello(3000).catch(() => null);
      if (!hello || hello.start === old) continue;
      try {
        await board.signIn(identity);
      } catch (error) {
        if (error.kind === 'offline') continue;
        if (!password || error.kind !== 'rejected') throw error;
        await board.signInWith(password.user, password.password);
      }
      return await board.json('status');
    }
  } finally {
    board.isLeaving = false;
    hideCover();
  }
}

/** The same, if there is something to try out: being here again proves that it works. */
async function waitForTrial(subject, password) {
  const back = `If something goes wrong, the board goes back to the previous ${subject} by itself: it can take up to 4 minutes.`;
  const status = await waitForRestart(`Trying out the new ${subject}`, `The board is restarting. ${back}`, password);
  if (!status.trial.active) {
    const reason = status.trial.error ? `: ${status.trial.error}` : '';
    throw new Failure('refused', `The new ${subject} did not work, and the board has gone back to the previous one${reason}`);
  }
  await board.json('confirm');
}

async function restartBoard() {
  if (!await ask('Restart the board?', 'The programs stop, and those of the start begin again. It takes about 15 seconds.', 'Restart')) return;
  await attempt(async () => {
    await board.json('restart');
    await waitForRestart('Restarting', 'This page comes back by itself.');
  }, 'The board has restarted');
  show();
}
async function powerOff() {
  if (!await ask('Turn off the board?', 'To start it again, you have to unplug it and plug it in.', 'Turn off', 'danger')) return;
  if (!await attempt(() => board.json('power-off'))) return;
  board.isLeaving = true;
  showCover('Turning off', 'Wait a moment before unplugging the board.');
  await sleep(8000);
  showCover('The board is off', 'You can unplug it. To start it again, plug it in.', false,
    button('Try to connect', 'restart', () => location.reload()));
}
