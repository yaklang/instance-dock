import { browser, type Browser } from 'wxt/browser';

interface PageSnapshot {
  url: string;
  text: string;
  controls: string;
}

interface RequestExpectation {
  method: string;
  path: string;
}

interface RequestEvidence extends RequestExpectation {
  startedAt: number;
  state: 'pending' | 'complete' | 'interrupted';
  status?: number;
}

interface ActionEvidence {
  tabId: number;
  frameId: number;
  documentId: string;
  before: PageSnapshot;
  startedAt: number;
  collect: boolean;
  overflow: boolean;
  requests: Map<string, RequestEvidence>;
}

const actions = new Map<string, ActionEvidence>();
const actionsByTab = new Map<number, ActionEvidence>();
const observationWindowMs = 5_000;
const minimumObservationMs = 600;
const writeMethods = new Set(['POST', 'PUT', 'PATCH', 'DELETE']);
const filter = { urls: ['http://*/*', 'https://*/*'], types: ['main_frame', 'sub_frame', 'xmlhttprequest'] } satisfies Browser.webRequest.RequestFilter;

export function beginActionEvidence(id: string, target: { tabId: number; frameId: number; documentId: string }, before: PageSnapshot, collect: boolean) {
  const { tabId, frameId, documentId } = target;
  const previous = actionsByTab.get(tabId);
  if (previous) previous.collect = false;
  const action = { tabId, frameId, documentId, before, startedAt: Date.now(), collect, overflow: false, requests: new Map() };
  actions.set(id, action);
  actionsByTab.set(tabId, action);
  if (actions.size > 64) {
    const oldest = actions.keys().next().value;
    if (oldest) discardActionEvidence(oldest);
  }
}

export function actionFrameId(id: string, tabId: number): number {
  const action = actions.get(id);
  return action?.tabId === tabId ? action.frameId : 0;
}

export function markActionDispatched(id: string, startedAt: number) {
  const action = actions.get(id);
  if (!action) return;
  action.startedAt = Math.max(action.startedAt, startedAt);
  for (const [requestId, request] of action.requests) {
    if (request.startedAt < action.startedAt) action.requests.delete(requestId);
  }
}

export function discardActionEvidence(id: string) {
  const action = actions.get(id);
  if (action && actionsByTab.get(action.tabId) === action) actionsByTab.delete(action.tabId);
  actions.delete(id);
}

export function clearActionEvidence(tabId: number) {
  for (const [id, action] of actions) if (action.tabId === tabId) discardActionEvidence(id);
}

browser.webRequest.onBeforeRequest.addListener((details) => {
  const action = actionsByTab.get(details.tabId);
  if (!action?.collect || details.frameId !== action.frameId || details.timeStamp < action.startedAt
    || details.timeStamp - action.startedAt > observationWindowMs || action.requests.has(details.requestId)) return;
  const source = new URL(action.before.url);
  const url = new URL(details.url);
  if (url.origin !== source.origin || (details.documentId && details.documentId !== action.documentId && details.type === 'xmlhttprequest')) return;
  if (action.requests.size >= 32 || url.pathname.length > 512) {
    action.overflow = true;
    return;
  }
  action.requests.set(details.requestId, { method: details.method, path: url.pathname, state: 'pending', startedAt: details.timeStamp });
}, filter);

function updateRequest(details: { tabId: number; requestId: string }, state: RequestEvidence['state'], status?: number) {
  for (const action of actions.values()) {
    if (action.tabId !== details.tabId) continue;
    const request = action.requests.get(details.requestId);
    if (!request) continue;
    request.state = state;
    request.status = status;
  }
}

browser.webRequest.onCompleted.addListener((details) => updateRequest(details, 'complete', details.statusCode), filter);
browser.webRequest.onErrorOccurred.addListener((details) => updateRequest(details, 'interrupted'), filter);

export function requestExpectation(value: unknown): RequestExpectation | undefined {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return;
  const { method, path } = value as Partial<RequestExpectation>;
  if (typeof method !== 'string' || !(method === 'GET' || writeMethods.has(method))) return;
  if (typeof path !== 'string' || !/^\/(?!\/)[^?#\\\s]{0,511}$/.test(path)) return;
  return { method, path };
}

export function verifyActionEvidence(
  id: string,
  tabId: number,
  snapshot: PageSnapshot,
  expected: { text?: string; url?: string; requireReadback?: boolean },
  request?: RequestExpectation,
  openedPage = false,
) {
  const normalize = (text: string) => text.replace(/\s+/g, ' ').trim();
  const matches = (state: PageSnapshot) => expected.url
    ? state.url === new URL(expected.url).href
    : state.text.includes(normalize(expected.text ?? ''));
  if (openedPage) return matches(snapshot) ? { status: 'verified' } : { status: 'pending', reason: 'condition_not_observed' };
  const action = actions.get(id);
  if (!action || action.tabId !== tabId) return { status: 'unverified', reason: 'evidence_unavailable' };
  const { before } = action;
  const evidence = {
    dom_changed: before.text !== snapshot.text || before.controls !== snapshot.controls,
    url_changed: before.url !== snapshot.url,
  };
  const matching = [...action.requests.values()].filter((entry) =>
    request ? entry.method === request.method && entry.path === request.path : writeMethods.has(entry.method));
  if (action.overflow || matching.length > 1) {
    return { status: 'unverified', reason: 'request_ambiguous', ...evidence };
  }
  const response = matching[0];
  const http_status = response?.status;
  if (response?.state === 'interrupted') return { status: 'unverified', reason: 'request_interrupted', ...evidence };
  if (http_status !== undefined && http_status >= 400) {
    return { status: 'failed', reason: 'http_error', http_status, ...evidence };
  }
  if (response?.state === 'pending' || (request && !response)) {
    return { status: 'pending', reason: response ? 'request_pending' : 'request_not_seen', ...evidence };
  }
  if (http_status !== undefined && (http_status < 200 || http_status >= 300)) {
    return { status: 'unverified', reason: 'request_inconclusive', http_status, ...evidence };
  }
  if (Date.now() - action.startedAt < minimumObservationMs) return { status: 'pending', ...evidence, http_status };
  if (response && writeMethods.has(response.method)) {
    return { status: 'observed', reason: 'readback_required', http_status, ...evidence };
  }
  if (expected.requireReadback) return { status: 'pending', reason: 'request_not_seen', http_status, ...evidence };
  if (matches(before)) return { status: 'unverified', reason: 'condition_preexisting', http_status, ...evidence };
  if (!matches(snapshot)) return { status: 'pending', reason: 'condition_not_observed', http_status, ...evidence };
  return { status: 'verified', http_status, ...evidence };
}
