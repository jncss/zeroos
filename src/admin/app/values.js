/* ---------- Values of the databases ---------- */

// The board sends them as texts: see src/admin/databases.rs. What is not there is null.

const KINDS = { int: 'whole number', unsigned: 'positive number', float: 'number', text: 'text', bytes: 'bytes', bool: 'yes or no' };
const kindName = (field) => field.time ? 'date' : KINDS[field.kind];
const isNumeric = ({ kind, time }) => !time && ['int', 'unsigned', 'float'].includes(kind);

const bits = new DataView(new ArrayBuffer(8));
const fromBits = (text) => { bits.setBigUint64(0, BigInt(`0x${text}`)); return bits.getFloat64(0); };
const toBits = (number) => { bits.setFloat64(0, number); return bits.getBigUint64(0).toString(16).padStart(16, '0'); };

/** The dates are microseconds since 1970, in universal time. Those that cannot be written stay as a number. */
function dateText(text) {
  const time = BigInt(text), rest = (time % 1000000n + 1000000n) % 1000000n;
  const date = new Date(Number((time - rest) / 1000n));
  const year = date.getUTCFullYear();
  if (!(year >= 0 && year <= 9999)) return text;
  const fraction = rest ? `.${String(rest).padStart(6, '0').replace(/0+$/, '')}` : '';
  return date.toISOString().slice(0, 19).replace('T', ' ') + fraction;
}
function readDate(text) {
  if (/^-?\d{12,}$/.test(text)) return readWhole(text, -(2n ** 63n), 2n ** 63n - 1n);
  const match = text.match(/^(\d{4}-\d\d-\d\d)(?:[ T](\d\d:\d\d)(?::(\d\d)(?:\.(\d{1,6}))?)?)?$/);
  const iso = match && `${match[1]}T${match[2] ?? '00:00'}:${match[3] ?? '00'}`;
  const time = iso ? Date.parse(`${iso}Z`) : NaN;
  // Some browsers take the 31st of February as another day.
  if (Number.isNaN(time) || new Date(time).toISOString().slice(0, 19) !== iso) throw new Error('the date must be like 2026-12-31 or 2026-12-31 23:59:59');
  return String(BigInt(time) * 1000n + BigInt((match[4] ?? '').padEnd(6, '0')));
}
function readWhole(text, min, max) {
  if (!/^[+-]?\d+$/.test(text)) throw new Error('it must be a whole number');
  const number = BigInt(text.replace('+', ''));
  if (number < min || number > max) throw new Error(`it must be from ${min} to ${max}`);
  return String(number);
}

/** A value, as people read it. */
function valueText(field, text) {
  if (field.time) return dateText(text);
  switch (field.kind) {
    case 'float': return String(fromBits(text));
    case 'bool': return text === 'true' ? 'yes' : 'no';
    case 'bytes': return text && `0x${text}`;
    default: return text;
  }
}
/** The opposite. It fails if it is not right. */
function readValue(field, written) {
  if (field.kind === 'text') return written;
  const text = written.trim();
  if (field.kind === 'bytes') {
    const digits = text.replace(/^0x/i, '').replace(/\s/g, '');
    if (digits.length % 2 || /[^\da-f]/i.test(digits)) throw new Error('it must be in hexadecimal, two digits for each byte');
    return digits.toLowerCase();
  }
  if (!text) throw new Error('a value is missing');
  if (field.time) return readDate(text);
  switch (field.kind) {
    case 'int': return readWhole(text, -(2n ** 63n), 2n ** 63n - 1n);
    case 'unsigned': return readWhole(text, 0n, 2n ** 64n - 1n);
    case 'bool': return String(text === 'yes');
    default: {
      const number = Number(text.replace(',', '.'));
      if (Number.isNaN(number) && text !== 'NaN') throw new Error('it must be a number');
      return toBits(number);
    }
  }
}
/** Whether the browser gives a text back as it was. */
const canBeWritten = (text) => !/[\u0000-\u0008\u000b-\u001f\u007f]/.test(text);

/** Where a value is written. `written` is what there is now, and `read` gives it as the board wants it. */
function valueInput(field, start, attributes = {}) {
  const common = { autocomplete: 'off', spellcheck: 'false', ...attributes };
  let element;
  if (field.kind === 'bool') {
    element = h('select', attributes, ['no', 'yes'].map((text) => h('option', { value: text }, text)));
    element.value = start || 'no';
  } else if (field.kind === 'text' || field.kind === 'bytes') {
    element = h('textarea', { rows: Math.min(8, Math.max(1, start.split('\n').length, Math.ceil(start.length / 60))), ...common });
    element.value = start;
  } else {
    element = h('input', { value: start, placeholder: field.time ? '2026-12-31 23:59:59' : null, ...common });
  }
  return {
    element,
    get written() { return element.value; },
    read() {
      try { return readValue(field, element.value); } catch (error) { throw new Error(`${field.name}: ${explain(error)}`); }
    },
  };
}
