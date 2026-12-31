// Watches the browser from behind: takes downloads over, answers the menu, and notes what pages
// play. It is put to sleep whenever nothing happens, so whatever has to last is in the storage.

import { Door, DoorError, inWords } from "./door.js";
import { bare, behind, Found, isPlaylist, media, wish } from "./found.js";
import { usable, withSecrets } from "./links.js";
import { linksOnPage } from "./page.js";
import { hostOf, isSpared, staysFor } from "./rules.js";
import { load } from "./settings.js";
import { size } from "./words.js";

/** A click with the key held is for a download that begins this soon. */
const HELD_FOR = 5000;
const MOST_POSTED = 50;
/** Streams of one page that are asked for their qualities. */
const MOST_ASKED = 4;
const EVERYWHERE = ["http://*/*", "https://*/*"];
const NOWHERE = "The page keeps this in its own memory. What it has loaded is behind the button of BloodLust in the browser.";
const PICTURE = "The page keeps this picture in its own memory, where BloodLust cannot reach it.";

const MENU = [
	{ id: "link", title: "Download link with BloodLust", contexts: ["link"] },
	{ id: "media", title: "Download with BloodLust", contexts: ["image", "video", "audio"] },
	{ id: "selection", title: "Download links in the selection with BloodLust", contexts: ["selection"] },
	{ id: "page", title: "Download all links on this page with BloodLust", contexts: ["page"] },
];

export function start(api, fetch = undefined) {
	const found = new Found(api);
	let heldUntil = 0;
	let noted = Promise.resolve();

	api.runtime.onInstalled.addListener(async ({ reason }) => {
		await api.contextMenus.removeAll();
		for (const item of MENU) api.contextMenus.create(item);
		if (reason === "install") await api.runtime.openOptionsPage();
	});

	api.action.setBadgeBackgroundColor({ color: "#8f0808" });
	api.runtime.onMessage.addListener((message, sender, answer) => {
		if (message?.held) heldUntil = Date.now() + HELD_FOR;
		if (typeof message?.playing !== "string") return undefined;
		const words = message.take ? takeForBar(message, sender) : message.look ? lookForBar(message, sender) : showInBar(message, sender);
		words.then(answer, () => answer());
		// The answer comes later.
		return true;
	});

	api.webRequest.onBeforeRequest.addListener(
		({ method, url }) => {
			// One after another, so that each sees what the one before has written.
			if (method !== "GET") noted = noted.then(() => notePosted(api, url)).catch(() => {});
		},
		{ urls: EVERYWHERE, types: ["main_frame", "sub_frame", "other"] },
	);
	api.webRequest.onResponseStarted.addListener(
		(answer) => {
			const one = answer.tabId >= 0 && media(answer);
			if (one) found.add(answer.tabId, one);
		},
		{ urls: EVERYWHERE, types: ["media", "xmlhttprequest", "object", "other"] },
		["responseHeaders"],
	);
	api.webNavigation.onCommitted.addListener(({ tabId, frameId }) => {
		if (frameId === 0) found.clear(tabId);
	});
	api.tabs.onRemoved.addListener((tabId) => found.clear(tabId));

	/** Hands a download over that the browser has begun. True when BloodLust has it now. */
	const takeOver = async (item) => {
		const settings = await load(api);
		await noted;
		const { posted = [] } = await api.storage.session.get("posted");
		const link = item.finalUrl || item.url;
		const reason = staysFor(item, settings, {
			held: Date.now() < heldUntil,
			posted: posted.includes(link),
		});
		heldUntil = 0;
		if (reason) return false;
		const name = (item.filename ?? "").split(/[\\/]/).at(-1);
		const links = await withSecrets(api, [{ url: link, name }], {
			page: item.referrer,
			storeId: item.cookieStoreId,
		});
		const trouble = await offer(settings, links);
		if (!trouble) return true;
		// Once is enough: after that the sign on the button says it.
		if (await mark(api, trouble)) await say(api, `${trouble} The browser downloads it itself.`);
		return false;
	};

	/** What a video plays, or nothing where BloodLust has to stay away. */
	const played = async ({ playing }, { tab, url }) => {
		const { bar, key, spared } = await load(api);
		if (!bar || !key || isSpared([hostOf(tab.url), hostOf(url)], spared)) return [];
		// The site that a file comes from may be one to leave alone, and not the page around it.
		return behind(await found.of(tab.id), playing).filter((one) => !isSpared([hostOf(one.url)], spared));
	};
	const showInBar = async (message, sender) => {
		const list = await played(message, sender);
		return list.map((one) => ({ url: one.url, name: one.name, size: one.size === null ? "" : size(one.size), many: one.kind === "stream" }));
	};
	/** The streams that play, each in all of its qualities, as `{ url, name, quality }`. */
	const lookForBar = async (message, sender) => {
		const door = new Door(await load(api), fetch);
		const list = await played(message, sender);
		const all = await Promise.all(
			list.map(async (one, at) => {
				if (one.kind !== "stream" || at >= MOST_ASKED) return { one, qualities: [] };
				const [link] = await linksOf(one, sender);
				// An older BloodLust knows no answer, and then the stream is there as it is.
				return { one, qualities: (await door.qualities(link).catch(() => [])) ?? [] };
			}),
		);
		// A player loads the list of all qualities, and after that the one it plays. Two films may differ in
		// what comes after the question mark.
		const inside = new Set(all.flatMap(({ qualities }) => qualities.map(({ url }) => url)));
		const whole = all.filter(({ one, qualities }) => qualities.length > 0 || !inside.has(one.url));
		return whole.flatMap(({ one: { url, name }, qualities }) => {
			if (qualities.length === 0) return [{ url, name, quality: "" }];
			return qualities.map(({ label }) => ({ url, name: whole.length === 1 ? label : `${label}, ${name}`, quality: label }));
		});
	};
	const linksOf = async (one, sender) =>
		withSecrets(api, [wish(one, sender.tab.title)], { page: sender.url, storeId: await storeOf(api, sender.tab) });
	/** Empty when BloodLust has it, or the words for why not. */
	const takeForBar = async (message, sender) => {
		// A stream may have been renewed meanwhile. Two films may differ in just that part.
		const isIt = ({ url, kind }) => url === message.take || (kind === "stream" && bare(url) === bare(message.take));
		const one = (await played(message, sender)).find(isIt);
		if (!one) return "The page plays something else by now.";
		const [link] = await linksOf(one, sender);
		const quality = one.kind === "stream" && typeof message.quality === "string" ? message.quality : "";
		const trouble = await offer(await load(api), [{ ...link, quality }]);
		if (trouble) await mark(api, trouble);
		return trouble ?? "";
	};

	/** What the menu was opened on, and the words for the case that there is nothing in it. */
	const menuWishes = async (info, tab) => {
		if (info.menuItemId === "link") return { links: [{ url: info.linkUrl }], text: "" };
		if (info.menuItemId === "media") {
			if (hostOf(info.srcUrl)) return { links: [{ url: info.srcUrl }], text: "" };
			if (info.mediaType === "image") return { links: [], text: "", none: PICTURE };
			// The page puts the film together itself. With a single stream it is clear which one.
			const streams = (await found.of(tab.id)).filter(({ kind }) => kind === "stream");
			const links = streams.length === 1 ? [{ url: streams[0].url, name: tab.title }] : [];
			return { links, text: "", none: NOWHERE };
		}
		const selected = info.menuItemId === "selection";
		const target = { tabId: tab.id, frameIds: [info.frameId ?? 0] };
		const text = selected ? info.selectionText : "";
		try {
			const [{ result }] = await api.scripting.executeScript({ target, func: linksOnPage, args: [selected] });
			return { links: result, text };
		} catch {
			return { links: [], text, none: "The browser lets no extension look into this page." };
		}
	};

	/** A single link goes to the browser. Of a stream that would save the list, and call it the film. */
	const withoutBloodLust = async (trouble, { menuItemId, srcUrl }, url) => {
		if (menuItemId === "media" && (url !== srcUrl || isPlaylist(url))) {
			await say(api, `${trouble} It has to run for this stream, because the browser cannot save it by itself.`);
			return;
		}
		await say(api, `${trouble} The browser downloads it itself.`);
		await api.downloads.download({ url });
	};

	/** Nothing when BloodLust has taken them, or the words for why not. */
	const offer = async (settings, links, text) => {
		try {
			await new Door(settings, fetch).offer(links, text);
		} catch (error) {
			if (error instanceof DoorError) return inWords(error);
			throw error;
		}
		await mark(api, "");
		return undefined;
	};

	if (api.downloads.onDeterminingFilename) {
		// Chromium asks for a name and waits, so that nothing is written before it is decided.
		api.downloads.onDeterminingFilename.addListener((item, suggest) => {
			takeOver(item)
				.then(async (taken) => {
					if (taken) await discard(api, item.id);
				})
				.finally(suggest);
			return true;
		});
	} else {
		api.downloads.onCreated.addListener(async (item) => {
			const running = await withSize(api, item);
			if (running && (await takeOver(running))) await discard(api, item.id);
		});
	}

	api.contextMenus.onClicked.addListener(async (info, tab) => {
		const wanted = await menuWishes(info, tab);
		const { wishes, left } = usable(wanted.links);
		if (wishes.length === 0 && !wanted.text) {
			await say(api, wanted.none ?? "There are no links here.");
			return;
		}
		const settings = await load(api);
		const links = await withSecrets(api, wishes, {
			page: info.frameUrl ?? info.pageUrl ?? tab?.url,
			storeId: await storeOf(api, tab),
		});
		const trouble = await offer(settings, links, wanted.text);
		if (!trouble) {
			if (left > 0) await say(api, `${left === 1 ? "1 link was" : `${left} links were`} left out. BloodLust takes 2,000 at a time.`);
			return;
		}
		await mark(api, trouble);
		if (info.menuItemId === "link" || info.menuItemId === "media") await withoutBloodLust(trouble, info, links[0].url);
		else await say(api, trouble);
	});
}

/** Private windows and containers have cookies of their own. */
export async function storeOf(api, tab) {
	if (tab?.cookieStoreId) return tab.cookieStoreId;
	const stores = await api.cookies.getAllCookieStores();
	return stores.find((store) => store.tabIds.includes(tab?.id))?.id;
}

async function notePosted(api, url) {
	const { posted = [] } = await api.storage.session.get("posted");
	await api.storage.session.set({ posted: [...posted.filter((other) => other !== url), url].slice(-MOST_POSTED) });
}

async function discard(api, id) {
	try {
		await api.downloads.cancel(id);
	} catch {
		// It is over already. The file is there, and so the list of the browser has to name it.
		return;
	}
	await api.downloads.erase({ id });
}

/**
 * The download as soon as its size is known, or nothing when it is over before that.
 *
 * Firefox tells of a download before it knows how large it is. It must not be paused meanwhile:
 * one that has no bytes yet could never go on, and would be lost if BloodLust is not there.
 */
async function withSize(api, item) {
	let now = item;
	for (let tries = 0; tries < 40 && now.totalBytes < 0 && now.bytesReceived <= 0; tries += 1) {
		await new Promise((next) => setTimeout(next, 50));
		[now] = await api.downloads.search({ id: item.id });
		if (now?.state !== "in_progress") return undefined;
	}
	return now;
}

function say(api, message) {
	const iconUrl = api.runtime.getURL("icons/128.png");
	return api.notifications.create("trouble", { type: "basic", iconUrl, title: "BloodLust", message });
}

/** Puts a sign on the button for as long as there is trouble. True when it is a new one. */
async function mark(api, trouble) {
	const { trouble: before = "" } = await api.storage.session.get("trouble");
	if (trouble === before) return false;
	await api.storage.session.set({ trouble });
	await api.action.setTitle({ title: trouble ? `BloodLust\n${trouble}` : "BloodLust" });
	await api.action.setBadgeText({ text: trouble && "!" });
	return true;
}
