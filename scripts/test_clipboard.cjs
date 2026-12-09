'use strict';

const assert = require('node:assert/strict');
const { Blob } = require('node:buffer');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const filename = path.resolve(__dirname, '..', 'public', 'app.js');
const source = fs.readFileSync(filename, 'utf8');
const shortUrl = 'https://links.example/new';
const originalClipboard = 'existing clipboard contents';
const flush = () => new Promise(setImmediate);

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((onResolve, onReject) => {
    resolve = onResolve;
    reject = onReject;
  });
  return { promise, resolve, reject };
}

function success(url = shortUrl) {
  return { ok: true, status: 200, json: async () => ({ Code: 1, ShortUrl: url }) };
}

function fixture({
  secure = true,
  clipboardItem = true,
  clipboardApi = true,
  writeTextAvailable = true,
  denyAutomatic = false,
  deferAutomatic = false,
  denyManual = false,
} = {}) {
  let activation = false;
  const state = { text: originalClipboard, writes: [], writeTexts: [], legacyCopies: [], requests: [] };
  const permission = deferAutomatic ? deferred() : null;

  class Element {
    value = '';
    href = '';
    hidden = false;
    textContent = '';
    dataset = {};
    style = {};
    classList = { toggle() {} };
    attributes = new Map();
    children = [];
    listeners = new Map();
    append(...children) {
      for (const child of children) child.parent = this;
      this.children.push(...children);
    }
    replaceChildren(...children) {
      for (const child of this.children) child.parent = null;
      this.children = [];
      this.append(...children);
    }
    remove() {
      if (this.parent) {
        this.parent.children = this.parent.children.filter((child) => child !== this);
        this.parent = null;
      }
    }
    addEventListener(type, listener) { this.listeners.set(type, listener); }
    setAttribute(name, value) { this.attributes.set(name, value); }
    removeAttribute(name) { this.attributes.delete(name); }
    focus() { document.activeElement = this; }
    select() {} // In the iOS fallback, select() alone does not guarantee a selection.
    setSelectionRange(start, end) { this.selection = [start, end]; }
    scrollIntoView() {}
  }

  const elements = Object.fromEntries([
    'theme-light', 'theme-dark', 'theme-system', 'shorten-form', 'long-url', 'short-key',
    'api-token', 'submit-button', 'form-error', 'result-section', 'result-link', 'copy-result',
    'result-announcement', 'history-list', 'history-empty', 'clear-history', 'toast', 'domain-prefix',
  ].map((id) => [id, new Element()]));
  elements['submit-button'].querySelector = () => new Element();
  elements['result-section'].hidden = true;
  elements['form-error'].hidden = true;
  elements.toast.hidden = true;
  elements['long-url'].value = 'https://destination.example/resource';
  const document = {
    readyState: 'complete',
    documentElement: new Element(),
    body: new Element(),
    getElementById: (id) => elements[id],
    querySelector: (selector) => elements[selector.slice(1)],
    createElement: (tag) => Object.assign(new Element(), { tag }),
    createElementNS: (_namespace, tag) => document.createElement(tag),
    execCommand(command) {
      const input = document.body.children.find((child) => child.tag === 'textarea');
      const selected = input?.selection?.[0] === 0 && input.selection[1] === input.value.length;
      state.legacyCopies.push({ command, active: activation, text: input?.value, selected });
      if (!activation || command !== 'copy' || !selected) return false;
      state.text = input.value;
      return true;
    },
  };

  class ClipboardItem {
    constructor(data) { this.data = data; }
  }

  function denied() {
    return new DOMException('Clipboard requires a user gesture or permission', 'NotAllowedError');
  }

  const clipboard = {
    async write(items) {
      state.writes.push({ active: activation, types: Object.keys(items[0].data) });
      if (!activation || denyAutomatic) throw denied();
      if (permission) await permission.promise;
      // Model WebKit checking the gesture now, then obtaining the bytes later.
      const blob = await items[0].data['text/plain'];
      if (!(blob instanceof Blob) || blob.type !== 'text/plain') throw new TypeError('Expected a plain-text Blob');
      state.text = await blob.text();
    },
    async writeText(text) {
      state.writeTexts.push({ active: activation, text });
      if (!activation || denyManual) throw denied();
      state.text = text;
    },
  };
  if (!writeTextAvailable) delete clipboard.writeText;
  const navigator = { clipboard: clipboardApi ? clipboard : undefined };
  vm.runInNewContext(source, {
    document,
    navigator,
    ClipboardItem: clipboardItem ? ClipboardItem : undefined,
    Blob,
    URL,
    AbortController,
    isSecureContext: secure,
    window: {
      isSecureContext: secure,
      navigator,
      ClipboardItem: clipboardItem ? ClipboardItem : undefined,
      Blob,
      location: { host: 'links.example' },
      matchMedia: () => ({ matches: true, addEventListener() {} }),
      addEventListener() {},
    },
    localStorage: {
      getItem: () => null,
      setItem() {},
      removeItem() {},
    },
    fetch() {
      const request = deferred();
      state.requests.push(request);
      return request.promise;
    },
    setTimeout: () => 1,
    clearTimeout() {},
  }, { filename });

  function gesture(id, event) {
    activation = true;
    try {
      return elements[id].listeners.get(event)({ preventDefault() {} });
    } finally {
      activation = false;
    }
  }

  const submit = () => gesture('shorten-form', 'submit');
  const clickCopy = () => gesture('copy-result', 'click');
  async function finish(response = success()) {
    const completion = submit();
    state.requests.at(-1).resolve(response);
    await completion;
    await flush();
  }
  return { document, elements, state, permission, submit, clickCopy, finish };
}

test('starts WebKit clipboard write in the submit gesture and only supplies a valid result', async () => {
  const { elements, state, submit } = fixture();
  const completion = submit();
  assert.deepEqual(state.writes, [{ active: true, types: ['text/plain'] }]);
  assert.equal(state.text, originalClipboard);
  assert.equal(elements['result-section'].hidden, true);

  const body = deferred();
  state.requests[0].resolve({ ok: true, status: 200, json: () => body.promise });
  await flush();
  assert.equal(state.text, originalClipboard, 'no empty copy while the response body is pending');

  body.resolve({ Code: 1, ShortUrl: shortUrl });
  await completion;
  await flush();
  assert.equal(state.text, shortUrl);
  assert.deepEqual(state.writeTexts, []);
  assert.equal(elements['result-section'].hidden, false);
  assert.equal(elements['result-link'].href, shortUrl);
  assert.equal(elements.toast.textContent, '已复制短链接');
});

test('a denied automatic write leaves the result visible and the copy button uses a fresh gesture', async () => {
  const { elements, state, finish, clickCopy } = fixture({ denyAutomatic: true });
  await finish();
  assert.equal(state.writes[0].active, true);
  assert.equal(state.text, originalClipboard);
  assert.equal(elements['result-section'].hidden, false);
  assert.equal(elements['result-link'].href, shortUrl);
  assert.equal(elements['form-error'].hidden, true);
  assert.equal(elements.toast.textContent, '短链接已生成，请点击「复制」。');

  clickCopy();
  await flush();
  assert.equal(state.text, shortUrl);
  assert.deepEqual(state.writeTexts.at(-1), { active: true, text: shortUrl });
  assert.equal(elements.toast.textContent, '已复制');
});

test('a pending automatic write does not block manual copy or override its feedback', async () => {
  const { elements, state, permission, submit, clickCopy } = fixture({ deferAutomatic: true });
  const completion = submit();
  state.requests[0].resolve(success());
  await flush();
  assert.equal(elements['result-section'].hidden, false);
  assert.equal(elements['submit-button'].disabled, false);
  assert.equal(state.text, originalClipboard);

  clickCopy();
  await flush();
  assert.equal(state.text, shortUrl);
  permission.reject(new DOMException('Denied', 'NotAllowedError'));
  await completion;
  await flush();
  assert.equal(elements.toast.textContent, '已复制');
});

test('invalid input does not start a network request or touch the clipboard', async () => {
  const { elements, state, submit } = fixture();
  elements['long-url'].value = 'not a URL';
  await submit();
  assert.equal(elements['form-error'].hidden, false);
  assert.deepEqual(state.requests, []);
  assert.deepEqual(state.writes, []);
  assert.deepEqual(state.writeTexts, []);
  assert.deepEqual(state.legacyCopies, []);
  assert.equal(state.text, originalClipboard);
});

for (const [name, fail] of [
  ['API refusal', (request) => request.resolve({ ok: true, status: 200, json: async () => ({ Code: 0 }) })],
  ['invalid short URL', (request) => request.resolve(success('javascript:void(0)'))],
  ['invalid JSON', (request) => request.resolve({ ok: true, status: 200, json: async () => { throw new SyntaxError(); } })],
  ['network failure', (request) => request.reject(new TypeError('network failure'))],
]) {
  test(name + ' does not overwrite the clipboard with an empty or stale result', async () => {
    const { elements, state, finish, submit } = fixture();
    await finish();
    assert.equal(state.text, shortUrl);
    state.text = originalClipboard;

    const completion = submit();
    fail(state.requests[1]);
    await completion;
    await flush();
    assert.equal(elements['result-section'].hidden, true);
    assert.equal(elements['form-error'].hidden, false);
    assert.equal(state.text, originalClipboard);
  });
}

test('a failed submission after clipboard permission is denied has no unhandled promise rejection', async () => {
  const { state, submit } = fixture({ denyAutomatic: true });
  const completion = submit();
  await flush(); // The browser rejects the write before asking for its data.
  state.requests[0].reject(new TypeError('network failure'));
  await completion;
  await flush();
  assert.equal(state.text, originalClipboard);
});

for (const [name, options] of [
  ['insecure context', { secure: false }],
  ['unavailable Clipboard API', { clipboardApi: false }],
  ['missing writeText method', { clipboardItem: false, writeTextAvailable: false }],
]) {
  test(name + ': manual copy selects all the text and removes the temporary textarea', async () => {
    const { document, elements, state, finish, clickCopy } = fixture(options);
    await finish();
    assert.deepEqual(state.writes, []);
    assert.equal(state.text, originalClipboard);
    assert.equal(elements['result-section'].hidden, false);

    clickCopy();
    await flush();
    assert.deepEqual(state.writeTexts, []);
    assert.deepEqual(state.legacyCopies.at(-1), { command: 'copy', active: true, text: shortUrl, selected: true });
    assert.deepEqual(document.body.children, []);
    assert.equal(document.activeElement, elements['copy-result']);
    assert.equal(state.text, shortUrl);
  });
}

test('without ClipboardItem, the copy button can still use writeText', async () => {
  const { state, finish, clickCopy } = fixture({ clipboardItem: false });
  await finish();
  assert.deepEqual(state.writes, []);
  assert.equal(state.text, originalClipboard);
  clickCopy();
  await flush();
  assert.deepEqual(state.writeTexts.at(-1), { active: true, text: shortUrl });
  assert.equal(state.text, shortUrl);
});

test('when manual clipboard permission is denied the link stays available for selection', async () => {
  const { elements, state, finish, clickCopy } = fixture({ denyAutomatic: true, denyManual: true });
  await finish();
  clickCopy();
  await flush();
  assert.deepEqual(state.writeTexts.at(-1), { active: true, text: shortUrl });
  assert.equal(state.text, originalClipboard);
  assert.equal(elements['result-section'].hidden, false);
  assert.equal(elements['result-link'].href, shortUrl);
  assert.match(elements.toast.textContent, /手动复制/);
});
