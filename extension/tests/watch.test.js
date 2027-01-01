import assert from "node:assert/strict";
import test from "node:test";

import { start } from "../lib/watch.js";
import { browser } from "./browser.js";

const FILE = {
	id: 7,
	url: "https://a.org/get",
	finalUrl: "https://files.a.org/castle.iso?t=1",
	referrer: "https://a.org/list",
	filename: "castle.iso",
	totalBytes: 5_000_000,
	incognito: false,
};

/** A door that answers with this status, or with nothing. */
function door(status) {
	const heard = [];
	const fetch = async (url, options) => {
		heard.push({ url, ...options, body: options.body && JSON.parse(options.body) });
		if (!status) throw new TypeError("refused");
		return new Response(status === 204 ? null : "{}", { status });
	};
	return { heard, fetch };
}

/** Lets Chromium begin a download, and waits until it is decided. */
async function begins(api, item) {
	const names = [];
	await Promise.all(
		(await api.downloads.onDeterminingFilename.fire(item, (name) => names.push(name))).map((waits) => assert.equal(waits, true)),
	);
	while (names.length === 0) await new Promise((next) => setImmediate(next));
	assert.deepEqual(names, [undefined]);
}

test("a download goes to BloodLust with what the browser would have sent, and leaves the browser", async () => {
	const cookies = { "files.a.org": [{ name: "a", value: "b", path: "/" }] };
	const api = browser({ cookies });
	const { heard, fetch } = door(204);
	start(api, fetch);
	await begins(api, FILE);
	assert.equal(heard.length, 1);
	assert.equal(heard[0].url, "http://127.0.0.1:17866/offer");
	assert.equal(heard[0].headers.Authorization, `Bearer ${"k".repeat(32)}`);
	const { offer, queue } = heard[0].body;
	assert.equal(queue, null);
	assert.deepEqual(Object.keys(offer).sort(), ["folder", "links", "queue", "quiet", "start", "text", "via"]);
	const [link] = offer.links;
	assert.deepEqual([link.url, link.name, link.page], [FILE.finalUrl, "castle.iso", "https://a.org/"]);
	const headers = Object.fromEntries(link.headers.map(({ name, value }) => [name, value]));
	assert.deepEqual(headers, { "User-Agent": navigator.userAgent, Cookie: "a=b" });
	assert.deepEqual(api.called("cancel"), [[7]]);
	assert.deepEqual(api.called("erase"), [[{ id: 7 }]]);
	assert.equal(api.called("notify").length, 0);
});

test("without BloodLust the browser goes on, and it is said once", async () => {
	const api = browser();
	const closed = door();
	start(api, (...what) => closed.fetch(...what));
	await begins(api, FILE);
	await begins(api, FILE);
	assert.equal(api.called("cancel").length, 0);
	const told = api.called("notify");
	assert.equal(told.length, 1);
	assert.equal(told[0][1].message, "BloodLust is not running. The browser downloads it itself.");
	assert.deepEqual(api.called("badge"), [[{ text: "!" }]]);

	closed.fetch = door(204).fetch;
	await begins(api, FILE);
	assert.deepEqual(api.called("badge").at(-1), [{ text: "" }]);
	assert.equal(api.called("cancel").length, 1);
});

test("a click with the key keeps one download with the browser, and an answer to a form stays there", async () => {
	const api = browser();
	const { heard, fetch } = door(204);
	start(api, fetch);
	await api.runtime.onMessage.fire({ held: true });
	await begins(api, FILE);
	assert.equal(heard.length, 0);
	await api.webRequest.onBeforeRequest.fire({ method: "POST", url: FILE.finalUrl });
	while (!api.storage.session.kept.posted) await new Promise((next) => setImmediate(next));
	await begins(api, FILE);
	assert.equal(heard.length, 0);
	await begins(api, { ...FILE, finalUrl: "https://a.org/other.iso" });
	assert.equal(heard.length, 1);
});

test("two forms that are sent at the same time are both known", async () => {
	const api = browser();
	const { heard, fetch } = door(204);
	start(api, fetch);
	const urls = ["https://a.org/one.iso", "https://a.org/two.iso"];
	await Promise.all(urls.map((url) => api.webRequest.onBeforeRequest.fire({ method: "POST", url })));
	for (const finalUrl of urls) await begins(api, { ...FILE, finalUrl });
	assert.equal(heard.length, 0);
});

test("a browser that cannot wait goes on until BloodLust has the download", async () => {
	const early = { ...FILE, finalUrl: undefined, filename: "/downloads/castle.iso", totalBytes: -1, bytesReceived: 0, state: "in_progress" };
	const begins = { ...early, bytesReceived: 1000 };
	const sized = { ...begins, totalBytes: 5_000_000, cookieStoreId: "container-2" };
	const run = async (status, searched) => {
		const api = browser({ chromium: false, searched });
		const { heard, fetch } = door(status);
		start(api, fetch);
		await api.downloads.onCreated.fire(early);
		return { api, offers: heard.length, cancels: api.called("cancel").length };
	};
	const taken = await run(204, [early, sized]);
	assert.deepEqual([taken.offers, taken.cancels], [1, 1]);
	assert.deepEqual(taken.api.called("cookies"), [[{ url: FILE.url, storeId: "container-2" }]]);
	assert.equal(taken.api.called("erase").length, 1);

	const away = await run(undefined, [sized]);
	assert.deepEqual([away.offers, away.cancels], [1, 0]);
	const unknown = await run(204, [begins]);
	assert.deepEqual([unknown.offers, unknown.cancels], [1, 1]);
	const small = await run(204, [{ ...sized, totalBytes: 10 }]);
	assert.deepEqual([small.offers, small.cancels], [0, 0]);
	for (const over of [{ ...sized, state: "complete" }, undefined]) {
		const done = await run(204, over ? [over] : []);
		assert.deepEqual([done.offers, done.cancels], [0, 0]);
	}
});

test("the menu sends links, and the browser takes a single one when BloodLust is away", async () => {
	const page = [
		{ url: "https://a.org/1.zip", name: "" },
		{ url: "https://a.org/2.zip", name: "two.zip" },
		{ url: "https://a.org/1.zip", name: "" },
	];
	const api = browser({ page });
	const open = door(204);
	start(api, open.fetch);
	const tab = { id: 2, url: "https://a.org/list" };
	const base = { pageUrl: tab.url, frameId: 0 };
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "link", linkUrl: "https://a.org/x" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "media", srcUrl: "https://a.org/y.png" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	await api.contextMenus.onClicked.fire({ ...base, menuItemId: "selection", selectionText: "a.org/3.zip" }, tab);
	const offers = open.heard.map(({ body }) => [body.offer.links.map(({ url }) => url), body.offer.text]);
	const both = ["https://a.org/1.zip", "https://a.org/2.zip"];
	assert.deepEqual(offers, [[["https://a.org/x"], ""], [["https://a.org/y.png"], ""], [both, ""], [both, "a.org/3.zip"]]);
	assert.equal(open.heard[0].body.offer.links[0].page, tab.url);
	const inner = "https://b.org/frame";
	await api.contextMenus.onClicked.fire({ ...base, frameUrl: inner, menuItemId: "link", linkUrl: "https://b.org/x" }, tab);
	assert.equal(open.heard.at(-1).body.offer.links[0].page, inner);
	assert.ok(api.called("cookies").every(([{ storeId }]) => storeId === "1"));

	const alone = browser({ page });
	start(alone, door().fetch);
	// The link is around a picture.
	const picture = { srcUrl: "https://a.org/y.png", mediaType: "image" };
	await alone.contextMenus.onClicked.fire({ ...base, ...picture, menuItemId: "link", linkUrl: "https://a.org/x" }, tab);
	await alone.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	assert.deepEqual(alone.called("download"), [[{ url: "https://a.org/x" }]]);
	const told = alone.called("notify").map(([, { message }]) => message);
	assert.deepEqual(told, ["BloodLust is not running. The browser downloads it itself.", "BloodLust is not running."]);

	// The list of a stream is no film, and nobody should think that it is.
	const playlist = "https://a.org/master.m3u8";
	const film = { ...base, menuItemId: "media", mediaType: "video" };
	for (const srcUrl of ["blob:https://a.org/1", playlist]) {
		const stream = browser();
		stream.storage.session.kept["found:2"] = [{ url: playlist, kind: "stream", name: "master.m3u8" }];
		start(stream, door().fetch);
		await stream.contextMenus.onClicked.fire({ ...film, srcUrl }, tab);
		assert.equal(stream.called("download").length, 0);
		const why = "BloodLust is not running. It has to run for this stream, because the browser cannot save it by itself.";
		assert.equal(stream.called("notify")[0][1].message, why);
	}

	const empty = browser();
	start(empty, door().fetch);
	await empty.contextMenus.onClicked.fire({ ...base, menuItemId: "page" }, tab);
	assert.equal(empty.called("notify")[0][1].message, "There are no links here.");
});

test("the menu says why it has nothing to send", async () => {
	const tab = { id: 2, url: "https://a.org/list", title: "The crypt" };
	const run = async (info, { found = [], script, page } = {}) => {
		const api = browser({ page });
		if (script) api.scripting.executeScript = async () => Promise.reject(script);
		if (found.length > 0) api.storage.session.kept["found:2"] = found;
		const { heard, fetch } = door(204);
		start(api, fetch);
		await api.contextMenus.onClicked.fire({ frameId: 0, pageUrl: tab.url, ...info }, tab);
		const links = heard.map(({ body }) => body.offer.links.map(({ url, name }) => [url, name]));
		return { links, texts: heard.map(({ body }) => body.offer.text), told: api.called("notify").map(([, { message }]) => message) };
	};
	const closed = { script: new Error("Cannot access contents of the page") };
	const shut = await run({ menuItemId: "page" }, closed);
	assert.deepEqual(shut, { links: [], texts: [], told: ["The browser lets no extension look into this page."] });
	// The words of the selection come from the browser itself.
	const words = await run({ menuItemId: "selection", selectionText: "a.org/3.zip" }, closed);
	assert.deepEqual(words, { links: [[]], texts: ["a.org/3.zip"], told: [] });

	const film = { menuItemId: "media", mediaType: "video", srcUrl: "blob:https://a.org/1" };
	const stream = { url: "https://a.org/master.m3u8", kind: "stream", name: "master.m3u8" };
	const other = { url: "https://a.org/ad.mp4", kind: "video", name: "ad.mp4" };
	const one = await run(film, { found: [other, stream] });
	assert.deepEqual(one, { links: [[[stream.url, "The crypt"]]], texts: [""], told: [] });
	const nowhere = "The page keeps this in its own memory. What it has loaded is behind the button of BloodLust in the browser.";
	for (const found of [[], [other], [stream, { ...stream, url: "https://a.org/2.m3u8" }]]) {
		assert.deepEqual(await run(film, { found }), { links: [], texts: [], told: [nowhere] });
	}
	const picture = await run({ menuItemId: "media", mediaType: "image", srcUrl: "data:image/png;base64,AA" }, { found: [stream] });
	assert.deepEqual(picture, { links: [], texts: [], told: ["The page keeps this picture in its own memory, where BloodLust cannot reach it."] });
	const mail = await run({ menuItemId: "link", linkUrl: "mailto:a@a.org" });
	assert.deepEqual(mail, { links: [], texts: [], told: ["There are no links here."] });
	const many = Array.from({ length: 2005 }, (_, at) => ({ url: `https://a.org/${at}`, name: "" }));
	assert.deepEqual((await run({ menuItemId: "page" }, { page: many })).told, ["5 links were left out. BloodLust takes 2,000 at a time."]);
	assert.deepEqual((await run({ menuItemId: "page" }, { page: many.slice(4) })).told, ["1 link was left out. BloodLust takes 2,000 at a time."]);
});

test("a download that is over while BloodLust hears of it stays in the list of the browser", async () => {
	const sized = { ...FILE, finalUrl: undefined, bytesReceived: 1000, state: "in_progress" };
	const api = browser({ chromium: false, searched: [sized] });
	api.downloads.cancel = async () => Promise.reject(new Error("Download 7 is already complete"));
	start(api, door(204).fetch);
	await api.downloads.onCreated.fire(sized);
	assert.equal(api.called("erase").length, 0);
});

test("a tab remembers what it played until it goes elsewhere", async () => {
	const api = browser();
	start(api, door(204).fetch);
	const answer = (url, type) => ({ tabId: 1, statusCode: 200, url, responseHeaders: [{ name: "Content-Type", value: type }] });
	const kept = () => (api.storage.session.kept["found:1"] ?? []).map(({ url }) => url);
	const until = async (count) => {
		while (kept().length !== count) await new Promise((next) => setImmediate(next));
	};
	await Promise.all([
		api.webRequest.onResponseStarted.fire(answer("https://a.org/a.mp4", "video/mp4")),
		api.webRequest.onResponseStarted.fire(answer("https://a.org/list.m3u8", "text/plain")),
		api.webRequest.onResponseStarted.fire(answer("https://a.org/page", "text/html")),
		api.webRequest.onResponseStarted.fire({ ...answer("https://a.org/b.mp4", "video/mp4"), tabId: -1 }),
	]);
	await until(2);
	assert.deepEqual(kept(), ["https://a.org/a.mp4", "https://a.org/list.m3u8"]);
	assert.deepEqual(api.called("badge").at(-1), [{ tabId: 1, text: "2" }]);
	await api.webNavigation.onCommitted.fire({ tabId: 1, frameId: 3 });
	await until(2);
	await api.webNavigation.onCommitted.fire({ tabId: 1, frameId: 0 });
	await until(0);
});

test("a new browser gets its menu, and its person the settings", async () => {
	const api = browser();
	start(api, door(204).fetch);
	await api.runtime.onInstalled.fire({ reason: "install" });
	await api.runtime.onInstalled.fire({ reason: "update" });
	assert.equal(api.called("menu").length, 8);
	assert.equal(api.called("menuGone").length, 2);
	assert.equal(api.called("options").length, 1);
});

test("the bar over a video offers what plays there, and sends it", async () => {
	const film = { url: "https://cdn.org/film.mp4?t=1", kind: "video", size: 48_000_000, name: "film.mp4" };
	const stream = { url: "https://cdn.org/master.m3u8?t=1", kind: "stream", size: null, name: "master.m3u8" };
	const sender = { tab: { id: 2, url: "https://a.org/watch", title: "The crypt" }, url: "https://player.org/frame" };
	const run = async (message, { settings, status = 204 } = {}) => {
		const api = browser({ settings: { bar: true, ...settings } });
		api.storage.session.kept["found:2"] = [film, stream];
		const { heard, fetch } = door(status);
		start(api, fetch);
		const answer = await new Promise((next) => api.runtime.onMessage.fire(message, sender, next));
		return { answer, sent: heard.flatMap(({ body }) => body.offer.links.map(({ url, name, page }) => [url, name, page])) };
	};
	const blob = "blob:https://a.org/1";
	assert.deepEqual((await run({ playing: film.url })).answer, [{ url: film.url, name: "film.mp4", size: "48.0 MB" }]);
	assert.deepEqual((await run({ playing: blob })).answer, [{ url: stream.url, name: "master.m3u8", size: "" }]);
	// Two films may differ only after the question mark, and one may come from elsewhere.
	const other = "https://cdn.org/film.mp4?t=2";
	assert.deepEqual((await run({ playing: other })).answer, [{ url: other, name: "film.mp4", size: "" }]);
	for (const settings of [{ bar: false }, { key: "" }, { spared: ["a.org"] }, { spared: ["player.org"] }]) {
		assert.deepEqual((await run({ playing: film.url }, { settings })).answer, []);
	}
	// The page may be fine while the files come from a site that is left alone.
	const settings = { spared: ["cdn.org"] };
	for (const playing of [film.url, blob]) assert.deepEqual((await run({ playing }, { settings })).answer, []);
	assert.deepEqual((await run({ playing: film.url, take: film.url }, { settings })).sent, []);

	const page = "https://player.org/";
	assert.deepEqual(await run({ playing: film.url, take: film.url }), { answer: "", sent: [[film.url, "film.mp4", page]] });
	// The address of a stream may have been renewed since the bar was drawn.
	const older = "https://cdn.org/master.m3u8?t=0";
	assert.deepEqual(await run({ playing: blob, take: older }), { answer: "", sent: [[stream.url, "The crypt", page]] });
	assert.deepEqual((await run({ playing: other, take: film.url })).sent, []);
	const gone = await run({ playing: blob, take: "https://cdn.org/else.mp4" });
	assert.deepEqual(gone, { answer: "The page plays something else by now.", sent: [] });
	assert.equal((await run({ playing: film.url, take: film.url }, { status: 401 })).answer, "BloodLust does not know this browser. Enter the key from its settings.");
});

test("a film is known by its first bytes, and the page gets all of it", async () => {
	const api = browser({ settings: { bar: true } });
	const filters = [];
	api.webRequest.filterResponseData = () => {
		const own = { written: [], write: (data) => own.written.push(data), disconnect: () => (own.gone = true) };
		filters.push(own);
		return own;
	};
	const { heard, fetch } = door(204);
	start(api, fetch);
	const comes = async (url, type, text, more = {}) => {
		const answer = { tabId: 1, requestId: url, url, method: "GET", type: "xmlhttprequest", statusCode: 200, responseHeaders: [{ name: "Content-Type", value: type }], ...more };
		const before = filters.length;
		await api.webRequest.onHeadersReceived.fire(answer);
		if (filters.length === before) return false;
		// The beginning comes in parts, and a short answer ends before there is enough of it.
		const parts = [text.slice(0, 4), text.slice(4)].map((part) => Uint8Array.from(part, (one) => one.charCodeAt(0)).buffer);
		for (const data of parts) filters.at(-1).ondata({ data });
		if (!filters.at(-1).gone) filters.at(-1).onstop();
		assert.deepEqual([filters.at(-1).written, filters.at(-1).gone], [parts, true]);
		return true;
	};
	assert.equal(await comes("https://a.org/get?list=1", "text/html; charset=utf-8", "\u00ef\u00bb\u00bf#EXTM3U\n#EXTINF:4,\n"), true);
	assert.equal(await comes("https://a.org/words", "text/plain", "What is #EXTM3U?"), true);
	assert.equal(await comes("https://a.org/film", "application/octet-stream", "\0\0\0\u0020ftypisom"), true);
	// What says plainly what it is, and what does not begin at its beginning, is left alone.
	assert.equal(await comes("https://a.org/data", "application/json", "#EXTM3U"), false);
	assert.equal(await comes("https://a.org/sent", "text/plain", "#EXTM3U", { method: "POST" }), false);
	assert.equal(await comes("https://a.org/later", "text/plain", "#EXTM3U", { statusCode: 206, responseHeaders: [{ name: "Content-Range", value: "bytes 100-200/300" }] }), false);
	await new Promise((next) => setTimeout(next, 20));
	const kept = api.storage.session.kept["found:1"].map(({ url, kind, name }) => [url, kind, name]);
	assert.deepEqual(kept, [["https://a.org/get?list=1", "stream", "get"], ["https://a.org/film", "video", "film.mp4"]]);
	const tab = { id: 1, url: "https://a.org/film", title: "The crypt" };
	await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1", take: "https://a.org/get?list=1" }, { tab, url: tab.url }, next));
	const [link] = heard.at(-1).body.offer.links;
	assert.deepEqual([link.name, link.stream], ["The crypt", true]);
});

test("a film that a page puts together itself is found by its files, but not by the pieces of a stream", async () => {
	const file = (name, kind = "video") => ({ url: `https://cdn.org/${name}`, kind, size: null, name });
	const pieces = [1, 2, 3, 4].map((at) => file(`piece-${at}.mp4`));
	const run = async (list) => {
		const api = browser({ settings: { bar: true } });
		api.storage.session.kept["found:2"] = list;
		start(api, door(204).fetch);
		const sender = { tab: { id: 2, url: "https://a.org/", title: "" }, url: "https://a.org/" };
		const answer = await new Promise((next) => api.runtime.onMessage.fire({ playing: "blob:https://a.org/1" }, sender, next));
		return answer.map(({ name }) => name);
	};
	assert.deepEqual(await run([file("film.mp4"), file("sound.m4a", "audio"), ...pieces]), ["film.mp4", "sound.m4a"]);
	// Whole films may be numbered, too.
	const films = [1, 2, 3, 4].map((at) => ({ ...file(`film${at}.mp4`), size: 700_000_000 }));
	assert.equal((await run([...films, ...pieces])).length, 4);
	assert.deepEqual(await run([file("film.mp4"), file("s.m3u8", "stream")]), ["s.m3u8"]);
});
