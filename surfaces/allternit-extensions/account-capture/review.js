// Runs only on an explicit click. No cookies, page HTML or URL payload in history.
export async function review(api, tab) {
  if (tab?.id == null || !/^https?:\/\//i.test(tab.url || '')) return;
  const [{ result }] = await api.scripting.executeScript({
    target: { tabId: tab.id },
    func: () => ({
      title: document.title.slice(0, 160),
      url: location.href,
      text: (window.getSelection()?.toString() || '').slice(0, 40000),
    }),
  });
  if (!result) return;
  const url = new URL(result.url);
  if (url.username || url.password || !['http:', 'https:'].includes(url.protocol)) return;
  const target = 'https://ai.allternit.com/share-to-app';
  const dest = await api.tabs.create({ url: target });
  if (dest.id == null) return;
  const send = async (tabId, change) => {
    if (tabId !== dest.id || change.status !== 'complete') return;
    api.tabs.onUpdated.removeListener(send);
    await api.scripting.executeScript({
      target: { tabId },
      args: [result, target],
      func: (draft, path) => {
        if (location.href !== path || window !== window.top) return;
        // The host consumes this once after mounting. It cannot trigger a send.
        document.documentElement.dataset.allternitShare = JSON.stringify(draft);
        window.dispatchEvent(new Event('allternit:share-review'));
      },
    });
  };
  api.tabs.onUpdated.addListener(send);
  setTimeout(() => api.tabs.onUpdated.removeListener(send), 30000);
  if (dest.status === 'complete') await send(dest.id, { status: 'complete' });
}
