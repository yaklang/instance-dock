import assert from 'node:assert/strict';
import { randomBytes, randomUUID } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { chromium } from 'playwright-core';
import { startBrowserUseFixture } from './browser-use-fixture.mjs';
import { resolveChromiumPath } from './resolve-chromium.mjs';

const profile = await mkdtemp(join(tmpdir(), 'browser-use-tabs-'));
const extension = resolve(import.meta.dirname, '..', '.output/chrome-mv3-enterprise');
const { origin, close } = await startBrowserUseFixture();
const rounds = Number(process.env.YTRAY_BROWSER_USE_ROUNDS ?? 20);
assert(Number.isInteger(rounds) && rounds > 0, 'YTRAY_BROWSER_USE_ROUNDS must be positive');
let context;
try {
  context = await chromium.launchPersistentContext(profile, {
    executablePath: await resolveChromiumPath(),
    headless: false,
    ignoreDefaultArgs: ['--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding'],
    args: [`--disable-extensions-except=${extension}`, `--load-extension=${extension}`,
      '--headless=new', '--window-size=1040,780'],
  });
  context.setDefaultTimeout(8_000);
  const worker = context.serviceWorkers()[0] ?? await context.waitForEvent('serviceworker');
  // Stand in for the native peer and exercise the production extension request handlers.
  await worker.evaluate(() => {
    const ports = new Map();
    const hellos = new Map();
    const replies = new Map();
    const selections = new Map();
    let nextPage = 0;
    chrome.runtime.connectNative = () => {
      const listeners = new Set();
      const disconnectListeners = new Set();
      const send = (message) => listeners.forEach((callback) => callback(message));
      let key;
      return {
        onMessage: { addListener: (callback) => listeners.add(callback) },
        onDisconnect: { addListener: (callback) => disconnectListeners.add(callback) },
        disconnect: () => {
          if (ports.get(key) === send) ports.delete(key);
          disconnectListeners.forEach((callback) => callback());
        },
        postMessage: (message) => {
          if (message.type === 'instance' || message.type === 'share') {
            key = message.type === 'instance' ? 'instance' : `page-${++nextPage}`;
            ports.set(key, send);
            hellos.set(key, message);
            queueMicrotask(() => send({
              type: 'ready', version: 1, page_id: key, workflow: true, action_evidence: message.action_evidence === true,
              frame_capture: message.frame_capture === true,
            }));
          }
          if (message.type === 'response') replies.get(message.id)?.(message);
          if (message.type === 'element_selected') selections.set(key, message);
        },
      };
    };
    globalThis.browserUseFixture = { ports, hellos, replies, selections };
  });
  const [foreground] = context.pages();
  const popup = await context.newPage();
  await popup.goto(new URL('/popup.html', worker.url()).href);
  const bootstrap = new URL('/ytray-bootstrap.html', worker.url());
  bootstrap.search = new URLSearchParams({
    manager: 'ytray', instanceId: randomUUID(), badge: 'A',
    target: origin + '/foreground', engineTarget: JSON.stringify({ mode: 'none' }),
    browserUseTicket: randomBytes(32).toString('base64'),
  }).toString();
  await foreground.goto(bootstrap.href);
  await foreground.waitForURL(origin + '/foreground');
  await foreground.bringToFront();
  const tabs = () => worker.evaluate(() => chrome.tabs.query({}));
  const foregroundId = (await tabs()).find((tab) => tab.url === origin + '/foreground').id;
  const active = async () => (await tabs()).find((tab) => tab.active && tab.windowId === foregroundWindow)?.id;
  const foregroundWindow = (await tabs()).find((tab) => tab.id === foregroundId).windowId;
  let calls = 0;
  const call = async (port, method, params, expectedError) => {
    calls++;
    const response = await worker.evaluate(async ({ port, method, params, id }) => {
      const { ports, replies } = globalThis.browserUseFixture;
      const end = performance.now() + 5_000;
      while (!ports.has(port) && performance.now() < end) await new Promise((resolve) => setTimeout(resolve, 50));
      if (!ports.has(port)) throw new Error(`No ${port} connection`);
      return new Promise((resolve, reject) => {
        const deadline = setTimeout(() => {
          replies.delete(id);
          reject(new Error(`Timed out waiting for ${method}`));
        }, 8_000);
        replies.set(id, (message) => {
          clearTimeout(deadline);
          replies.delete(id);
          resolve(message);
        });
        ports.get(port)({ type: 'request', id, method, params });
      });
    }, { port, method, params, id: randomUUID().replaceAll('-', '') });
    if (expectedError) {
      assert.equal(response.error?.code, expectedError, JSON.stringify(response));
      return;
    }
    assert(!response.error, JSON.stringify({ method, params, error: response.error }));
    return response.result;
  };
  const hello = (port) => worker.evaluate((port) => globalThis.browserUseFixture.hellos.get(port), port);

  const [target, first] = await Promise.all([
    context.waitForEvent('page'),
    call('instance', 'open', { url: origin + '/first', group_name: 'Test task' }),
  ]);
  assert.equal((await hello('instance')).open_options, true);
  const { group_id } = await hello(first.page_id);
  assert.match(group_id, /^[0-9a-f-]{36}$/);
  const [secondTab, second] = await Promise.all([
    context.waitForEvent('page'),
    call('instance', 'open', { url: origin + '/second', background: true, group_id }),
  ]);
  assert.equal((await hello(second.page_id)).group_id, group_id);
  assert.notEqual(first.page_id, second.page_id);
  await target.waitForURL(origin + '/first');
  await secondTab.waitForURL(origin + '/second');
  const all = await tabs();
  const firstTabInfo = all.find((tab) => tab.url === origin + '/first');
  assert.equal(all.find((tab) => tab.url === origin + '/second').groupId, firstTabInfo.groupId);
  const group = await worker.evaluate((id) => chrome.tabGroups.get(id), firstTabInfo.groupId);
  assert.equal(group.title, 'Test task');
  assert.equal(await active(), foregroundId);

  const capture = await call(first.page_id, 'observe', { capture_id: randomUUID() });
  assert.equal(await active(), foregroundId);
  const click = () => call(first.page_id, 'click', {
    capture_id: capture.capture_id,
    node_id: capture.nodes.find((node) => node.label === 'Apply').node_id,
  });
  assert.equal((await click()).feedback_visible, false);
  assert.equal(await target.locator('#apply').getAttribute('data-clicks'), '1');
  assert.equal(await secondTab.locator('#apply').getAttribute('data-clicks'), null);
  assert.equal(await active(), foregroundId);

  const blank = await context.newPage();
  await blank.bringToFront();
  const blankId = await active();
  const observer = popup.getByRole('switch', { name: '观察模式' });
  assert.equal(await observer.getAttribute('aria-checked'), 'false');
  await observer.evaluate((button) => button.click());
  await observer.and(popup.locator('[aria-checked="true"]')).waitFor();
  assert.equal((await click()).feedback_visible, false);
  assert.equal(await active(), blankId);
  await target.bringToFront();
  assert.equal((await click()).feedback_visible, true);
  assert.equal(await active(), firstTabInfo.id);
  assert.equal(await target.locator('#apply').getAttribute('data-clicks'), '3');
  const outline = target.locator('[data-ytray-action-feedback]');
  await outline.waitFor({ state: 'visible' });
  assert.equal(await outline.evaluate((box) => getComputedStyle(box).borderTopColor), 'rgb(240, 68, 82)');
  if (process.env.YTRAY_OBSERVER_SCREENSHOT) {
    await target.screenshot({ path: process.env.YTRAY_OBSERVER_SCREENSHOT, clip: { x: 0, y: 0, width: 526, height: 135 } });
  }
  assert.equal((await call(first.page_id, 'type', {
    capture_id: capture.capture_id,
    node_id: capture.nodes.find((node) => node.tag === 'input').node_id,
    text: 'Observed input',
  })).feedback_visible, true);
  assert.equal(await target.locator('#marker').inputValue(), 'Observed input');
  const scrolled = await call(first.page_id, 'scroll', { delta_y: 240 });
  assert.equal(scrolled.scroll_y, 240);
  assert.equal(scrolled.feedback_visible, true);
  await call(first.page_id, 'scroll', { delta_y: -240 });
  await call(first.page_id, 'clear_feedback', {});
  const pendingClick = click();
  await outline.waitFor({ state: 'visible' });
  await foreground.bringToFront();
  await pendingClick;
  assert.equal(await target.locator('#apply').getAttribute('data-clicks'), '4');
  assert.equal(await active(), foregroundId);

  await foreground.bringToFront();
  await foreground.locator('#marker').focus();
  await outline.waitFor({ state: 'detached' });
  await worker.evaluate(() => {
    globalThis.browserUseFixture.focusChanges = [];
    chrome.tabs.onActivated.addListener((event) => globalThis.browserUseFixture.focusChanges.push(['tab', event.tabId]));
    chrome.windows.onFocusChanged.addListener((windowId) => globalThis.browserUseFixture.focusChanges.push(['window', windowId]));
  });
  const observe = (pageId) => call(pageId, 'observe', { capture_id: randomUUID() });
  const nodeAction = (pageId, method, observation, label, extra, error) => {
    const node = observation.nodes.find((node) => node.label === label);
    assert(node, `Missing ${label} in ${observation.title}`);
    return call(pageId, method, { capture_id: observation.capture_id, node_id: node.node_id, ...extra }, error);
  };
  const frameworks = [];
  for (const framework of ['plain', 'react', 'vue']) {
    const url = origin + '/' + framework;
    const response = await call('instance', 'open', { url, group_id });
    const page = context.pages().find((entry) => entry.url() === url);
    await page.getByRole('button', { name: 'Save', exact: true }).waitFor();
    frameworks.push({ framework, page, pageId: response.page_id });
  }
  // The three pages run independently, with requests serialized inside each page.
  await Promise.all(frameworks.map(async ({ framework, page, pageId }) => {
    for (let round = 0; round < rounds; round++) {
      const capture = await observe(pageId);
      const message = `${framework} 中文 ✓ ${round}`;
      const notes = `first line\nsecond line ${round}`;
      const priority = round % 2 === 0 ? 'high' : 'low';
      await nodeAction(pageId, 'type', capture, 'Message', { text: message });
      await nodeAction(pageId, 'type', capture, 'Notes', { text: notes });
      await nodeAction(pageId, 'type', capture, 'Priority', { text: priority });
      assert.equal((await nodeAction(pageId, 'click', capture, 'Flag')).feedback_visible, false);
      await nodeAction(pageId, 'click', capture, 'Save');
      assert.deepEqual(JSON.parse(await page.locator('output').textContent()), [message, notes, priority, round % 2 === 0]);
      await nodeAction(pageId, 'scroll', capture, 'Scroll target');
      assert(await page.evaluate(() => scrollY > 300), 'Background node scroll did not move');
      await call(pageId, 'scroll', { delta_y: -5000 });
    }
    const capture = await observe(pageId);
    await nodeAction(pageId, 'click', capture, 'Pointer action');
    assert.equal(await page.locator('#pointer').getAttribute('data-received'), 'pointer');
    const before = context.pages().length;
    await nodeAction(pageId, 'click', capture, 'Cancel link');
    assert.equal(await page.locator('#cancelled').getAttribute('data-received'), 'click');
    assert.equal(context.pages().length, before);
    await nodeAction(pageId, 'type', capture, 'Read only', { text: 'blocked' }, 'node_not_actionable');
    await nodeAction(pageId, 'click', capture, 'Disabled', undefined, 'node_not_actionable');
    await nodeAction(pageId, 'click', capture, 'Replace control');
    await nodeAction(pageId, 'click', capture, 'Replace control', undefined, 'stale_node');
  }));
  const pageId = frameworks[0].pageId;
  const linkCapture = await observe(pageId);
  const [opened, linkResult] = await Promise.all([
    context.waitForEvent('page'),
    nodeAction(pageId, 'click', linkCapture, 'Open another tab'),
  ]);
  await opened.waitForURL(origin + '/destination');
  assert(linkResult.opened_page_id);
  assert.equal((await observe(linkResult.opened_page_id)).url, origin + '/destination');
  assert.equal(await active(), foregroundId);
  assert.equal(await foreground.evaluate(() => document.activeElement?.id), 'marker');
  assert.deepEqual(await worker.evaluate(() => globalThis.browserUseFixture.focusChanges), []);

  const auxiliaryUrl = origin + '/auxiliary';
  const auxiliary = await worker.evaluate((url) => chrome.windows.create({ url, focused: false }), auxiliaryUrl);
  assert(auxiliary?.id);
  await foreground.bringToFront();
  const auxiliaryPage = await worker.evaluate(async (url) => {
    const { hellos } = globalThis.browserUseFixture;
    for (let attempt = 0; attempt < 60; attempt++) {
      const page = [...hellos].find(([key, hello]) => key !== 'instance' && hello.url === url);
      if (page) return page[0];
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }, auxiliaryUrl);
  assert(auxiliaryPage, 'The active tab in the second window was not shared');
  await worker.evaluate((windowId) => chrome.windows.update(windowId, { state: 'minimized' }), auxiliary.id);
  await worker.evaluate(() => { globalThis.browserUseFixture.focusChanges = []; });
  const minimized = await observe(auxiliaryPage);
  assert.equal((await nodeAction(auxiliaryPage, 'click', minimized, 'Apply')).feedback_visible, false);
  const secondWindow = await worker.evaluate((windowId) => chrome.windows.get(windowId), auxiliary.id);
  assert.equal(secondWindow.state, 'minimized');
  assert.equal(secondWindow.focused, false);
  assert.equal(await active(), foregroundId);
  assert.deepEqual(await worker.evaluate(() => globalThis.browserUseFixture.focusChanges), []);

  await observer.evaluate((button) => button.click());
  const checkPage = frameworks[0];
  const observed = await observe(checkPage.pageId);
  const receiptText = 'Receipt fixture 中文';
  await nodeAction(checkPage.pageId, 'type', observed, 'Message', { text: receiptText });
  const actionId = randomUUID().replaceAll('-', '');
  await nodeAction(checkPage.pageId, 'click', observed, 'Save', { action_id: actionId });
  const verify = async (id, expected_text, expected_request) => {
    const deadline = Date.now() + 3_000;
    while (true) {
      const result = await call(checkPage.pageId, 'verify', { action_id: id, expected_text, expected_request });
      if (result.status !== 'pending' || Date.now() >= deadline) return result;
      await new Promise((resolve) => setTimeout(resolve, 120));
    }
  };
  assert.equal((await verify(actionId, receiptText)).status, 'verified');
  const unchanged = randomUUID().replaceAll('-', '');
  await nodeAction(checkPage.pageId, 'click', observed, 'Save', { action_id: unchanged });
  assert.equal((await verify(unchanged, receiptText)).reason, 'condition_preexisting');
  const preview = await call(checkPage.pageId, 'preview_state', { action_id: actionId });
  assert(preview.target_id);
  assert(preview.bounds.width > 0 && preview.bounds.width < 1);

  await checkPage.page.evaluate(() => {
    const scenario = document.createElement('section');
    scenario.innerHTML = `
      <button>Unavailable API</button><button>Optimistic API</button><button>Interrupted API</button>
      <output id="network-result"></output>
      <label>Trust input <input id="trust-input"></label>
      <label>Reset input <input id="reset-input"></label>
      <div contenteditable="true" aria-label="Rich editor" id="rich"><strong>ab</strong><em>cd</em></div>`;
    document.body.prepend(scenario);
    const paths = ['/workflow-unavailable', '/workflow-optimistic', '/workflow-interrupted'];
    Array.from(scenario.querySelectorAll('button')).forEach((button, index) => {
      button.addEventListener('click', () => {
        scenario.querySelector('output').textContent = button.textContent + ' page success';
        void fetch(paths[index], { method: 'POST' }).catch(() => undefined);
      });
    });
    const trusted = document.querySelector('#trust-input');
    trusted.addEventListener('input', event => {
      if (event.isTrusted) trusted.dataset.accepted = trusted.value;
    });
    trusted.addEventListener('beforeinput', event => {
      if (event.data === 'reject-by-page') event.preventDefault();
    });
    const reset = document.querySelector('#reset-input');
    reset.addEventListener('input', () => setTimeout(() => { reset.value = ''; }, 30));
  });
  const probe = await observe(checkPage.pageId);
  for (const [label, path, status, reason, http] of [
    ['Unavailable API', '/workflow-unavailable', 'failed', 'http_error', 503],
    ['Optimistic API', '/workflow-optimistic', 'observed', 'readback_required', 200],
    ['Interrupted API', '/workflow-interrupted', 'unverified', 'request_interrupted', undefined],
  ]) {
    const id = randomUUID().replaceAll('-', '');
    await nodeAction(checkPage.pageId, 'click', probe, label, { action_id: id });
    const result = await verify(id, label + ' page success', { method: 'POST', path });
    assert.equal(result.status, status);
    assert.equal(result.reason, reason);
    assert.equal(result.http_status, http);
    assert.equal(result.dom_changed, true);
  }
  await nodeAction(checkPage.pageId, 'type', probe, 'Reset input', { text: 'transient' }, 'input_rejected');
  const native = await nodeAction(checkPage.pageId, 'type', probe, 'Trust input', { text: '中文 ✓', input_method: 'native' });
  assert.equal(native.input_method, 'native');
  assert.equal(native.value_checked, true);
  assert.equal(await checkPage.page.locator('#trust-input').getAttribute('data-accepted'), '中文 ✓');
  await nodeAction(checkPage.pageId, 'type', probe, 'Trust input',
    { text: 'reject-by-page', input_method: 'native' }, 'input_rejected');

  const editor = checkPage.page.locator('#rich');
  await editor.evaluate((element) => {
    element.focus({ preventScroll: true });
    const range = document.createRange();
    range.setStart(element.querySelector('strong').firstChild, 1);
    range.collapse(true);
    const selection = document.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  });
  await nodeAction(checkPage.pageId, 'type', probe, 'Rich editor', { text: '中', mode: 'insert' });
  assert.equal(await editor.locator('strong').textContent(), 'a中b');
  assert.equal(await editor.locator('em').textContent(), 'cd');

  const cdp = await context.newCDPSession(checkPage.page);
  await checkPage.page.locator('#trust-input').evaluate((element) => element.focus({ preventScroll: true }));
  await cdp.send('Input.imeSetComposition', { text: 'shi', selectionStart: 3, selectionEnd: 3 });
  await nodeAction(checkPage.pageId, 'type', probe, 'Trust input', { text: 'other' }, 'input_composition_active');
  await cdp.send('Input.insertText', { text: '是' });
  await checkPage.page.waitForFunction(() => document.querySelector('#trust-input').value.endsWith('是'));
  await checkPage.page.locator('#trust-input').evaluate((element) => element.blur());
  await cdp.detach();
  await nodeAction(checkPage.pageId, 'type', probe, 'Trust input', { text: '', input_method: 'native' });
  assert.equal(await checkPage.page.locator('#trust-input').inputValue(), '');

  for (const { framework, page, pageId } of frameworks.slice(1)) {
    const capture = await observe(pageId);
    const text = `${framework} 原生输入\n下一行`;
    await nodeAction(pageId, 'type', capture, 'Notes', { text, input_method: 'native' });
    await nodeAction(pageId, 'click', capture, 'Save');
    assert.equal(JSON.parse(await page.locator('output').textContent())[1], text);
  }

  await checkPage.page.evaluate(() => {
    const button = document.createElement('button');
    button.textContent = 'Update URL';
    button.onclick = () => history.pushState({}, '', '?changed=1');
    document.body.prepend(button);
  });
  const navigation = randomUUID().replaceAll('-', '');
  await nodeAction(checkPage.pageId, 'click', await observe(checkPage.pageId), 'Update URL', { action_id: navigation });
  await checkPage.page.waitForURL(origin + '/plain?changed=1');
  await new Promise((resolve) => setTimeout(resolve, 700));
  const newUrl = await call(checkPage.pageId, 'verify', { action_id: navigation, expected_url: origin + '/plain?changed=1' });
  assert.equal(newUrl.status, 'verified');
  assert.equal(newUrl.url_changed, true);

  const embeddedUrl = origin + '/embedded';
  const embedded = await call('instance', 'open', { url: embeddedUrl, group_id });
  const embeddedPage = context.pages().find((entry) => entry.url() === embeddedUrl);
  const form = embeddedPage.frameLocator('iframe[title="Application"]');
  await form.getByRole('button', { name: 'Prepare application' }).waitFor();
  const outer = await observe(embedded.page_id);
  assert.deepEqual(outer.frames.map((frame) => frame.url), [origin + '/embedded-form']);
  assert(!outer.nodes.some((node) => node.label === 'Applicant'));
  const tab = (await tabs()).find((tab) => tab.url === embeddedUrl);
  const otherFrame = await worker.evaluate(async (tabId) =>
    (await chrome.webNavigation.getAllFrames({ tabId })).find((frame) => frame.url.startsWith('http://localhost:'))?.frameId, tab.id);
  assert(otherFrame);
  await call(embedded.page_id, 'observe', { frame_id: otherFrame, capture_id: randomUUID() }, 'frame_unavailable');
  const observeForm = () => call(embedded.page_id, 'observe', { frame_id: outer.frames[0].frame_id, capture_id: randomUUID() });
  const formState = await observeForm();
  assert.equal(formState.frame_id, outer.frames[0].frame_id);
  await nodeAction(embedded.page_id, 'type', formState, 'Applicant', { text: '中文测试' });
  await nodeAction(embedded.page_id, 'click', formState, 'Prepare application');
  await nodeAction(embedded.page_id, 'click', formState, 'Prepare application', undefined, 'stale_node');
  const modal = await observeForm();
  await nodeAction(embedded.page_id, 'click', modal, 'Prepare application', undefined, 'node_obscured');
  await embeddedPage.evaluate(() => {
    const cover = document.createElement('div');
    cover.id = 'cover';
    cover.style.cssText = 'position:fixed;inset:0;background:#0003;z-index:10';
    document.body.append(cover);
  });
  await nodeAction(embedded.page_id, 'click', modal, 'Confirm application', undefined, 'node_obscured');
  assert.equal(await form.locator('output').textContent(), '');
  const submittedId = randomUUID().replaceAll('-', '');
  const submission = nodeAction(embedded.page_id, 'click', modal, 'Confirm application', { action_id: submittedId });
  await new Promise((resolve) => setTimeout(resolve, 200));
  await embeddedPage.locator('#cover').evaluate((cover) => cover.remove());
  await submission;
  assert.equal(await form.locator('output').textContent(), 'Application 中文测试 #1');
  const checked = await call(embedded.page_id, 'verify', {
    action_id: submittedId,
    expected_text: 'Application 中文测试 #1',
    expected_request: { method: 'POST', path: '/workflow-unavailable' },
  });
  assert.equal(checked.status, 'failed');
  assert.equal(checked.http_status, 503);
  const outerScroll = await embeddedPage.evaluate(() => scrollY);
  assert((await call(embedded.page_id, 'scroll', { delta_y: 45 })).scroll_y > 0);
  assert.equal(await embeddedPage.evaluate(() => scrollY), outerScroll);
  const embeddedDocument = embeddedPage.frames().find((frame) => frame.url() === origin + '/embedded-form');
  await embeddedPage.locator('iframe[title="Application"]').evaluate((element) => { element.src = '/embedded-form?second=1'; });
  await embeddedDocument.waitForURL(origin + '/embedded-form?second=1');
  await nodeAction(embedded.page_id, 'click', modal, 'Confirm application', undefined, 'stale_node');

  assert.equal(await active(), foregroundId);
  assert.equal(await foreground.evaluate(() => document.activeElement?.id), 'marker');
  assert.deepEqual(await worker.evaluate(() => globalThis.browserUseFixture.focusChanges), []);
  await target.bringToFront();
  await target.locator('#apply').evaluate((button) => {
    const filled = document.createElement('div');
    filled.style.cssText = 'position:absolute;top:100px;left:-10000px';
    for (let i = 0; i < 420; i++) filled.append(document.createElement('button'));
    button.before(filled);
  });
  assert(!(await observe(first.page_id)).nodes.some((node) => node.label === 'Apply'));
  const start = await popup.evaluate((tabId) => chrome.runtime.sendMessage({ action: 'browser-use.selection.start', payload: { tabId } }), firstTabInfo.id);
  assert.equal(start.ok, true, start.error);
  await target.locator('ytray-element-picker').waitFor({ state: 'attached' });
  await target.locator('#apply').click();
  assert.equal(await target.locator('#apply').getAttribute('data-clicks'), '4', 'Selecting should not dispatch a click to the site');
  const selection = await worker.evaluate(async (pageId) => {
    const { selections } = globalThis.browserUseFixture;
    for (let attempt = 0; attempt < 40 && !selections.has(pageId); attempt++)
      await new Promise((resolve) => setTimeout(resolve, 50));
    return selections.get(pageId);
  }, first.page_id);
  assert.equal(selection?.label, 'Apply');
  const picked = await call(first.page_id, 'observe_selection', { selection_id: selection.id, capture_id: randomUUID() });
  assert.equal(picked.selected_node.label, 'Apply');
  assert.equal(picked.nodes[0].node_id, picked.selected_node.node_id);
  await target.locator('#apply').evaluate((button) => button.replaceWith(button.cloneNode(true)));
  await call(first.page_id, 'observe_selection', { selection_id: selection.id, capture_id: randomUUID() }, 'stale_selection');
  console.log(JSON.stringify({ frameworks: frameworks.map(({ framework }) => framework), rounds, requests: calls, unexpectedFocusEvents: 0 }));
} finally {
  await context?.close();
  await close();
  await rm(profile, { recursive: true, force: true });
}
