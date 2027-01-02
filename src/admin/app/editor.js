/* ---------- Code in colours ---------- */

/** What the pieces of a language are like. The first one that fits counts. */
const LANGUAGES = (() => {
  const words = (text) => String.raw`\b(?:${text.replaceAll(' ', '|')})\b`;
  const language = (kinds) => new RegExp(Object.entries(kinds).map(([kind, pattern]) => `(?<${kind}>${pattern})`).join('|'), 'g');
  // What is not closed goes on until the end. The limits are so that no text, however odd, takes long.
  const slashes = String.raw`\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`, hash = String.raw`(?<!\S)#[^\n]*`;
  const double = String.raw`"(?:\\[\s\S]|[^"\\])*(?:"|$)`, inLine = String.raw`"(?:\\.|[^"\\\n])*"?|'(?:\\.|[^'\\\n])*'?`;
  const number = String.raw`\b\d\w*(?:\.\d\w*)?`, type = String.raw`\b[A-Z]\w*`;
  const rust = language({
    comment: slashes, string: String.raw`\bb?r(?<hashes>#*)"[\s\S]*?(?:"\k<hashes>|$)|\bb?${double}|${double}|\bb'(?:\\.|[^\\'\n])'|'(?:\\(?:u\{\w*\}|x\w\w|.)|[^\\'\n])'`,
    extra: String.raw`#!?\[[^\]\n]{0,200}\]|\b[a-z_]\w*!(?!=)`, number,
    keyword: words('as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self static struct super trait true type unsafe use where while'),
    type: String.raw`${words('bool char str [iu](?:8|16|32|64|128|size) f32 f64')}|${type}|'[a-z_]\w*`,
  });
  const c = language({
    comment: slashes, extra: String.raw`(?<![^\n])[ \t]*#[ \t]*\w+`, string: inLine, number,
    keyword: words('auto break case catch class const constexpr continue default delete do else enum extern false for goto if inline namespace new nullptr private protected public return sizeof static struct switch template this throw true try typedef typename union using virtual volatile while NULL'),
    type: String.raw`${words('bool char double float int long short signed unsigned void \\w+_t')}|${type}`,
  });
  const script = language({
    comment: slashes, string: String.raw`${inLine}|${'`'}(?:\\[\s\S]|[^${'`'}\\])*(?:${'`'}|$)`, number,
    keyword: words('async await break case catch class const continue default delete do else export extends false finally for from function if import in instanceof interface let new null of return static super switch this throw true try type typeof undefined var void while yield'), type,
  });
  const python = language({
    comment: '#[^\\n]*', string: String.raw`"""[\s\S]*?(?:"""|$)|'''[\s\S]*?(?:'''|$)|${inLine}`, extra: String.raw`(?<![^\n])[ \t]*@[\w.]+`, number,
    keyword: words('and as assert async await break class continue def del elif else except False finally for from global if import in is lambda None nonlocal not or pass raise return self True try while with yield'), type,
  });
  const lua = language({
    comment: String.raw`--\[(?<equals>=*)\[[\s\S]*?(?:\]\k<equals>\]|$)|--[^\n]*`, string: String.raw`\[(?<signs>=*)\[[\s\S]*?(?:\]\k<signs>\]|$)|${inLine}`,
    extra: String.raw`<(?:const|close)>|::\w+::|\b(?:coroutine|debug|io|math|os|package|string|table|utf8)(?=\.\w)`, number,
    keyword: words('and break do else elseif end false for function global goto if in local nil not or repeat return then true until while'), type,
  });
  const shell = language({
    comment: hash, string: String.raw`${double}|'[^']*(?:'|$)`, extra: String.raw`\$(?:\w+|\{[^}\n]{0,200}\}|[#?@*!$])`, number,
    keyword: words('case do done elif else esac exit export fi for function if in local return then while'),
  });
  const pairs = language({
    comment: String.raw`(?<!\S)[#;][^\n]*`, type: String.raw`(?<![^\n])[ \t]*\[[^\n]*\]`, extra: String.raw`(?<![^\n])[ \t-]*[\w."-]+(?=[ \t]*[=:])`, string: inLine, number, keyword: words('true false null yes no'),
  });
  const json = language({ extra: String.raw`"(?:\\.|[^"\\\n])*"(?=\s*:)`, string: String.raw`"(?:\\.|[^"\\\n])*"?`, number, keyword: words('true false null') });
  const css = language({ comment: String.raw`\/\*[\s\S]*?(?:\*\/|$)`, string: inLine, keyword: String.raw`@[\w-]+|!important`, number: String.raw`#[\da-fA-F]{3,8}\b|(?<![\w-])-?\d*\.?\d+(?:%|\w*)`, extra: String.raw`(?<![\w-])[\w-]{1,60}(?=\s{0,9}:[^{};]{0,300}[;}])` });
  const markup = language({ comment: String.raw`<!--[\s\S]*?(?:-->|$)`, keyword: String.raw`<[\/!?]?[\w:-]+|[\/?]?>`, extra: String.raw`(?<![\w:-])[\w:-]{1,60}(?==["'])`, string: String.raw`(?<==)(?:"[^"]*"|'[^']*')` });
  return { rs: rust, lua, c, h: c, cpp: c, hpp: c, ino: c, js: script, mjs: script, ts: script, py: python, sh: shell, toml: pairs, ini: pairs, conf: pairs, yaml: pairs, yml: pairs, json, css, html: markup, xml: markup, svg: markup };
})();

/** The text in pieces, each one with its kind. */
function* colour(text, language) {
  let end = 0;
  for (const match of text.matchAll(language)) {
    if (!match[0]) continue;
    if (match.index > end) yield [text.slice(end, match.index), ''];
    yield [match[0], Object.keys(match.groups).find((kind) => match.groups[kind] !== undefined && kind !== 'hashes')];
    end = match.index + match[0].length;
  }
  if (end < text.length) yield [text.slice(end), ''];
}

/** Where a file is written: `area`, and `element` with what has to be shown. The colours are under the
 *  text, which cannot be seen, so that writing, choosing and undoing are those of the browser. */
function editor(name, text, attributes) {
  /** With more, writing would be slow. */
  const MAX_COLOURED = 100 * 1024;
  const area = h('textarea', { rows: 24, spellcheck: 'false', 'aria-label': name, ...attributes });
  area.value = text;
  area.setSelectionRange(0, 0); // otherwise, it opens at the end
  const extension = name.split('.').pop().toLowerCase();
  if (!Object.hasOwn(LANGUAGES, extension) || text.length > MAX_COLOURED) return { area, element: area };
  const code = h('code', {});
  const draw = () => {
    const pieces = area.value.length > MAX_COLOURED ? [[area.value, '']] : [...colour(area.value, LANGUAGES[extension])];
    code.replaceChildren(...pieces.map(([piece, kind]) => kind ? h('span', { class: `is-${kind}` }, piece) : piece));
  };
  area.wrap = 'off';
  area.addEventListener('input', draw);
  area.addEventListener('scroll', () => { code.style.transform = `translate(${-area.scrollLeft}px, ${-area.scrollTop}px)`; });
  draw();
  return { area, element: h('div', { class: 'code' }, h('pre', { 'aria-hidden': 'true' }, code), area) };
}

/** Lets somebody change a text. `save` gets its new content and, if there is an `other` button, whether it
 *  is that one. */
function editText(name, text, { save, ...options }) {
  const { area, element } = editor(name, text);
  // Browsers change the ends of the lines.
  const ends = text.includes('\r\n') ? '\r\n' : '\n';
  return dialog({ title: name, isWide: true, accept: 'Save', content: [element], ...options,
    onsubmit: (isOther) => save(utf8(area.value.replace(/\r?\n/g, ends)), isOther) });
}
