import { browser } from 'wxt/browser';
import { ExtensionError } from '@/shared/errors';

const KEY_PREFIX = 'session.ytray-browser-use-group.';
const GROUP_ID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;

export interface BrowserUseGroup {
  id: string;
  title: string;
  windowId: number;
  chromeId: number;
}

interface StoredGroup {
  instanceId: string;
  chromeId: number;
}

export async function resolveBrowserUseGroup(id: string, instanceId: string): Promise<BrowserUseGroup> {
  if (!GROUP_ID.test(id)) throw new ExtensionError('invalid_arguments', '请使用 Browser Use 返回的标签组 ID');
  id = id.toLowerCase();
  const key = KEY_PREFIX + id;
  const stored = (await browser.storage.session.get(key))[key] as StoredGroup | undefined;
  if (stored?.instanceId !== instanceId) throw new ExtensionError('group_unavailable', '此标签组不属于当前浏览器实例');
  const group = await browser.tabGroups.get(stored.chromeId).catch(() => undefined);
  if (!group) {
    await browser.storage.session.remove(key);
    throw new ExtensionError('group_unavailable', '标签组已关闭，请新建标签组');
  }
  return { id, title: (group.title ?? '').slice(0, 80), windowId: group.windowId, chromeId: group.id };
}

export async function groupBrowserUseTab(
  tabId: number,
  windowId: number,
  instanceId: string,
  title: string,
  existing?: BrowserUseGroup,
): Promise<BrowserUseGroup> {
  if (existing) {
    await browser.tabs.group({ tabIds: [tabId], groupId: existing.chromeId });
    return existing;
  }
  const chromeId = await browser.tabs.group({ tabIds: [tabId], createProperties: { windowId } });
  await browser.tabGroups.update(chromeId, { title });
  const id = crypto.randomUUID();
  await browser.storage.session.set({ [KEY_PREFIX + id]: { instanceId, chromeId } satisfies StoredGroup });
  return { id, title, windowId, chromeId };
}
