import { browser } from 'wxt/browser';
import { ExtensionError } from '@/shared/errors';

interface WorkflowDocument {
  id: string;
  url: string;
  target: { tabId: number; documentId: string };
}

type ReadRequest =
  | { kind: 'snapshot' }
  | { kind: 'verify'; expectedText?: string; expectedUrl?: string }
  | { kind: 'preview'; actionId: string };

export function isWorkflowReference(value: unknown): value is string {
  return typeof value === 'string' && value.length === 32 && /^[0-9a-f]{32}$/.test(value);
}

export async function readWorkflowPage(page: WorkflowDocument, request: ReadRequest) {
  const [injection] = await browser.scripting.executeScript({
    target: { tabId: page.target.tabId, documentIds: [page.target.documentId] },
    world: 'ISOLATED',
    func: (shared: { id: string; url: string }, request: ReadRequest) => {
      const grant = Reflect.get(globalThis, Symbol.for('com.yaklang.browser.use.grant.v1'));
      if (location.href !== shared.url || grant !== shared.id) return { error: 'stale_document' } as const;
      if (request.kind !== 'preview') {
        const normalize = (text: string) => text.replace(/\s+/g, ' ').trim();
        if (request.kind === 'snapshot') {
          const controls = Array.from(document.querySelectorAll('form,input,button,select,textarea,[role="alert"],[role="status"],[aria-busy]'))
            .slice(0, 200).map((element) => [
              element.tagName,
              element.matches(':disabled'),
              element instanceof HTMLInputElement && element.checked,
              element.getAttribute('aria-invalid') === 'true',
              element.getAttribute('aria-busy') === 'true',
              element.hasAttribute('hidden'),
              element.childElementCount,
            ].join('/')).join('|');
          return { url: location.href, text: normalize((document.body?.innerText || '').slice(0, 100_000)), controls };
        }
        const matched = typeof request.expectedUrl === 'string'
          ? location.href === new URL(request.expectedUrl).href
          : normalize((document.body?.innerText || '').slice(0, 100_000)).includes(normalize(request.expectedText || ''));
        return { matched };
      }
      if (document.querySelector('input[type="password"], input[autocomplete="one-time-code"]')) {
        return { error: 'preview_sensitive' } as const;
      }
      const markers = Reflect.get(globalThis, Symbol.for('com.yaklang.browser.use.markers')) as Map<string, Element> | undefined;
      const element = markers?.get(request.actionId);
      if (!element?.isConnected) return { error: 'preview_stale' } as const;
      const viewport = window.visualViewport;
      const width = viewport?.width || innerWidth;
      const height = viewport?.height || innerHeight;
      const offsetX = viewport?.offsetLeft || 0;
      const offsetY = viewport?.offsetTop || 0;
      const rect = element.getBoundingClientRect();
      const left = Math.max(0, rect.left - offsetX);
      const top = Math.max(0, rect.top - offsetY);
      const right = Math.min(width, rect.right - offsetX);
      const bottom = Math.min(height, rect.bottom - offsetY);
      if (right <= left || bottom <= top) return { error: 'preview_stale' } as const;
      const rounded = (value: number) => Math.round(value * 10_000) / 10_000;
      return {
        bounds: { x: rounded(left / width), y: rounded(top / height), width: rounded((right - left) / width), height: rounded((bottom - top) / height) },
        viewport: { x: viewport?.pageLeft ?? scrollX, y: viewport?.pageTop ?? scrollY, width, height },
      };
    },
    args: [{ id: page.id, url: page.url }, request],
  }).catch(() => []);
  const result = injection?.result;
  if (!result) throw new ExtensionError('stale_document', '网页已变化，请重新观察');
  if ('error' in result) {
    const messages = {
      stale_document: '网页已变化，请重新观察',
      preview_stale: '原操作目标已经变化或不在当前画面',
      preview_sensitive: '登录或验证页面不提供预览',
    };
    throw new ExtensionError(result.error!, messages[result.error!]);
  }
  return result;
}

export async function pickWorkflowElement(page: WorkflowDocument, id: string) {
  const [injection] = await browser.scripting.executeScript({
    target: { tabId: page.target.tabId, documentIds: [page.target.documentId] },
    world: 'ISOLATED',
    func: (shared: { id: string; url: string }, id: string) => {
      const grantKey = Symbol.for('com.yaklang.browser.use.grant.v1');
      const pickerKey = Symbol.for('com.yaklang.browser.use.picker');
      const selectionKey = Symbol.for('com.yaklang.browser.use.selections');
      const valid = () => !document.hidden && location.href === shared.url && Reflect.get(globalThis, grantKey) === shared.id;
      if (!valid()) return null;
      const previous = Reflect.get(globalThis, pickerKey);
      if (typeof previous === 'function') previous();
      const selector = 'a[href],button,input,select,textarea,summary,[role="button"],[role="link"],[role="checkbox"],[role="radio"],[role="tab"],[contenteditable="true"]';
      const host = document.createElement('ytray-element-picker');
      host.style.cssText = 'all:initial!important;position:fixed!important;inset:0!important;pointer-events:none!important;z-index:2147483647!important';
      const root = host.attachShadow({ mode: 'closed' });
      const outline = document.createElement('div');
      outline.style.cssText = 'position:fixed;display:none;box-sizing:border-box;border:2px solid #ec394b;border-radius:4px;background:#ec394b10';
      const hint = document.createElement('span');
      hint.textContent = '点击要选取的元素 · Esc 取消';
      hint.style.cssText = 'position:fixed;top:12px;left:50%;transform:translateX(-50%);background:#25262a;color:white;padding:6px 10px;border-radius:6px;font:13px system-ui,sans-serif';
      root.append(outline, hint);
      document.documentElement.append(host);
      return new Promise<{ id: string; label: string } | null>((resolve) => {
        const candidate = (event: Event) => event.composedPath().find((node): node is Element =>
          node instanceof Element && node.matches(selector) && !node.closest('[inert]'));
        const move = (event: PointerEvent) => {
          const rect = event.isTrusted ? candidate(event)?.getBoundingClientRect() : undefined;
          outline.style.display = rect ? 'block' : 'none';
          if (rect) Object.assign(outline.style, { left: rect.left + 'px', top: rect.top + 'px', width: rect.width + 'px', height: rect.height + 'px' });
        };
        const click = (event: MouseEvent) => {
          if (!event.isTrusted || !valid()) return;
          event.preventDefault();
          event.stopImmediatePropagation();
          const element = candidate(event);
          if (!element?.isConnected) return;
          const selections = (Reflect.get(globalThis, selectionKey) as Map<string, Element> | undefined) ?? new Map();
          selections.set(id, element);
          if (selections.size > 12) selections.delete(selections.keys().next().value!);
          Reflect.set(globalThis, selectionKey, selections);
          const label = (element.getAttribute('aria-label') || element.getAttribute('title') || element.getAttribute('placeholder')
            || (element.matches('button,a,summary') ? element.textContent : '') || element.tagName.toLowerCase())
            .replace(/\s+/g, ' ').trim().slice(0, 120);
          cancel({ id, label });
        };
        const key = (event: KeyboardEvent) => {
          if (!event.isTrusted || event.key !== 'Escape') return;
          event.preventDefault();
          cancel(null);
        };
        const dismiss = () => cancel(null);
        const pressEvents = ['pointerdown', 'pointerup', 'mousedown', 'mouseup'];
        const preventPress = (event: Event) => {
          if (!event.isTrusted || !valid()) return;
          event.preventDefault();
          event.stopImmediatePropagation();
        };
        const cancel = (selection: { id: string; label: string } | null = null) => {
          clearTimeout(timer);
          window.removeEventListener('pointermove', move, true);
          window.removeEventListener('click', click, true);
          window.removeEventListener('keydown', key, true);
          for (const type of pressEvents) window.removeEventListener(type, preventPress, true);
          window.removeEventListener('pagehide', dismiss);
          document.removeEventListener('visibilitychange', dismiss);
          host.remove();
          Reflect.deleteProperty(globalThis, pickerKey);
          resolve(selection);
        };
        const timer = window.setTimeout(dismiss, 30_000);
        Reflect.set(globalThis, pickerKey, cancel);
        window.addEventListener('pointermove', move, true);
        window.addEventListener('click', click, true);
        window.addEventListener('keydown', key, true);
        for (const type of pressEvents) window.addEventListener(type, preventPress, true);
        window.addEventListener('pagehide', dismiss);
        document.addEventListener('visibilitychange', dismiss);
      });
    },
    args: [{ id: page.id, url: page.url }, id],
  });
  return injection?.result;
}
