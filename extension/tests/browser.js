// A browser that does only what the extension asks of it, and remembers all of it.

function event() {
	const listeners = [];
	return {
		addListener: (listener, ...more) => listeners.push({ listener, more }),
		/** Calls them, waits for what they do, and gives back what they gave. */
		fire: (...what) => Promise.all(listeners.map(({ listener }) => listener(...what))),
	};
}

function area(kept) {
	return {
		kept,
		get: async (keys) => {
			const wanted = typeof keys === "string" ? [keys] : keys;
			const names = Array.isArray(wanted) ? wanted : Object.keys(wanted);
			const defaults = Array.isArray(wanted) ? {} : wanted;
			const there = names.filter((name) => name in kept).map((name) => [name, structuredClone(kept[name])]);
			return { ...defaults, ...Object.fromEntries(there) };
		},
		set: async (values) => void Object.assign(kept, structuredClone(values)),
		remove: async (name) => void delete kept[name],
	};
}

export function browser({ settings = {}, cookies = {}, chromium = true, page = [], searched = [] } = {}) {
	const calls = [];
	const note = (name, answer) => async (...what) => {
		calls.push([name, ...what]);
		return typeof answer === "function" ? answer(...what) : answer;
	};
	return {
		calls,
		called: (name) => calls.filter(([other]) => other === name).map(([, ...what]) => what),
		action: {
			setBadgeBackgroundColor: note("badgeColor"),
			setBadgeText: note("badge"),
			setTitle: note("title"),
		},
		contextMenus: { create: note("menu"), removeAll: note("menuGone"), onClicked: event() },
		cookies: {
			getAll: note("cookies", ({ url }) => cookies[new URL(url).hostname] ?? []),
			getAllCookieStores: async () => [
				{ id: "0", tabIds: [1] },
				{ id: "1", tabIds: [2] },
			],
		},
		downloads: {
			cancel: note("cancel"),
			download: note("download"),
			erase: note("erase"),
			search: note("search", () => searched.splice(0, 1)),
			onCreated: event(),
			onDeterminingFilename: chromium ? event() : undefined,
		},
		notifications: { create: note("notify") },
		runtime: {
			getURL: (path) => `extension:/${path}`,
			openOptionsPage: note("options"),
			onInstalled: event(),
			onMessage: event(),
		},
		scripting: { executeScript: note("script", [{ result: page }]) },
		storage: { local: area({ key: "k".repeat(32), ...settings }), session: area({}) },
		tabs: { onRemoved: event() },
		webNavigation: { onCommitted: event() },
		webRequest: { onBeforeRequest: event(), onHeadersReceived: event(), onResponseStarted: event() },
	};
}
