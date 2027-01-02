/* ---------- Messages and questions ---------- */

function toast(text, kind = '') {
  const message = h('div', { class: `toast ${kind}` }, h('div', { class: 'grow' }, text));
  document.getElementById('toasts').append(message);
  setTimeout(() => message.remove(), kind === 'bad' ? 9000 : 4500);
}
/**
 * Message with a bar, for something that takes a while. If it can be cancelled, there is a button
 * for it, and the next `set` fails.
 */
function progress(text, canCancel = false) {
  let isCancelled = false;
  const label = h('div', {}, text), holder = h('div', {}, bar(0));
  const cancel = canCancel && button('Cancel', null, () => {
    isCancelled = true;
    cancel.disabled = true;
    label.textContent = 'Cancelling…';
  });
  const message = h('div', { class: 'toast' }, h('div', { class: 'grow' }, label, holder), cancel);
  document.getElementById('toasts').append(message);
  return {
    label(text) { label.textContent = text; },
    set(share) {
      if (isCancelled) throw new Failure('cancelled', 'Cancelled');
      holder.firstChild.firstChild.style.width = `${share * 100}%`;
    },
    get isCancelled() { return isCancelled; },
    end() { message.remove(); },
  };
}

/** Shows a dialog. `onsubmit` can return an error to keep it open. With `other`, there is one more button
 *  to accept, and `onsubmit` gets whether it is the one that has been pressed. */
function dialog({ title, content = [], accept = 'Accept', other = '', kind = '', isWide = false, onsubmit = () => null }) {
  return new Promise((resolve) => {
    let result = null;
    const problem = h('p', { class: 'banner bad hidden' });
    const confirm = h('button', { class: `primary ${kind}`, type: 'submit' }, accept);
    const second = other && h('button', { type: 'submit' }, other);
    const setBusy = (isBusy) => { for (const button of [confirm, second]) if (button) button.disabled = isBusy; };
    const form = h('form', {
      async onsubmit(event) {
        event.preventDefault();
        setBusy(true);
        try {
          result = await onsubmit(Boolean(second) && event.submitter === second) ?? true;
          box.close();
        } catch (error) {
          problem.textContent = explain(error);
          problem.classList.remove('hidden');
          setBusy(false);
        }
      },
    }, h('h2', {}, title), content, problem,
      h('footer', {}, h('button', { type: 'button', onclick: () => box.close() }, 'Cancel'), second, confirm));
    const box = h('dialog', { class: isWide ? 'wide' : '', onclose() { box.remove(); resolve(result); } }, form);
    document.body.append(box);
    box.showModal();
  });
}
const ask = (title, text, accept, kind = '') => dialog({ title, content: [h('p', { class: 'muted' }, text)], accept, kind });
async function askText(title, label, value, accept, action) {
  const input = h('input', { value, required: true, autocomplete: 'off', spellcheck: 'false' });
  const answer = dialog({ title, content: [h('label', { class: 'field' }, label, input)], accept, onsubmit: () => action(input.value.trim()) });
  input.focus();
  const dot = value.lastIndexOf('.');
  input.setSelectionRange(0, dot > 0 ? dot : value.length);
  return answer;
}

/** Runs something from a button, and tells if it goes wrong. */
async function attempt(action, done) {
  try {
    const result = await action();
    if (done) toast(done);
    return result ?? true;
  } catch (error) {
    if (error.kind === 'signed-out') return showLogin(explain(error)), null;
    toast(explain(error), error.kind === 'cancelled' ? '' : 'bad');
    return null;
  }
}
