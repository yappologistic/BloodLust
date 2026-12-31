import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

const bar = await readFile(new URL("../bar.js", import.meta.url), "utf8");

/** Only as much of a page as the bar needs. */
class HTMLElement {
	style = { all: {}, setProperty: (name, value) => (this.style.all[name] = value) };
	append() {}
	replaceChildren(...all) {
		this.rows = all;
	}
	remove() {}
	setAttribute() {}
	addEventListener(name, act) {
		if (name === "click") this.press = () => act({ isTrusted: true });
	}
	matches = () => false;
	querySelector = () => null;
	attachShadow = () => new HTMLElement();
}

class HTMLVideoElement extends HTMLElement {
	isConnected = true;
	currentSrc = "https://a.org/film.mp4";
	checkVisibility = () => true;
	getBoundingClientRect = () => ({ left: 0, right: 640, top: 0, bottom: 360, width: 640, height: 360 });
}

/** A page with the bar in it: what it has asked the background, and what it has laid over the page. */
function page({ root = new HTMLElement(), fullscreenElement = null, answers, clock = Date, choices } = {}) {
	const [asked, laid, made, listeners] = [[], [], [], {}];
	const make = () => made[made.push(new HTMLElement()) - 1];
	root.append = (one) => laid.push(one);
	const document = {
		documentElement: root,
		fullscreenElement,
		createElement: make,
		createElementNS: () => new HTMLElement(),
	};
	const sendMessage = async (what) => {
		asked.push(what);
		await answers?.shift();
		if (choices) return choices(what);
		return [{ url: what.playing, name: "film.mp4", size: "" }];
	};
	runInNewContext(bar, {
		HTMLElement,
		HTMLVideoElement,
		document,
		Date: clock,
		chrome: { runtime: { id: "own", sendMessage } },
		addEventListener: (name, listener) => (listeners[name] = listener),
		requestAnimationFrame: () => {},
	});
	const settled = () => new Promise((next) => setImmediate(next));
	const plays = (target, isTrusted = true) => {
		listeners.playing({ target, isTrusted });
		return settled();
	};
	const points = () => {
		listeners.pointermove({ target: root, clientX: 9, clientY: 9 });
		return settled();
	};
	const own = (name) => made.findLast(({ className }) => className === name);
	const close = () => own("close").press();
	return { asked, laid, plays, points, close, own };
}

test("the bar comes with a video that plays, and reads from the left on every page", async () => {
	const { asked, laid, plays } = page();
	await plays(new HTMLVideoElement());
	assert.equal(asked.length, 1);
	assert.equal(laid.length, 1);
	assert.equal(laid[0].style.all.direction, "ltr");
});

test("nothing is asked for a video that a script only says is playing", async () => {
	const { asked, plays } = page();
	await plays(new HTMLVideoElement(), false);
	assert.deepEqual(asked, []);
});

test("nothing is asked or laid over a video that fills the screen, or in a picture", async () => {
	for (const where of [{ fullscreenElement: {} }, { root: {} }]) {
		const { asked, laid, plays, points } = page(where);
		await plays(new HTMLVideoElement());
		await points();
		assert.deepEqual([asked, laid], [[], []]);
	}
});

test("a video that the page has thrown away is not kept", async () => {
	const { plays, points } = page();
	const [old, next] = [new HTMLVideoElement(), new HTMLVideoElement()];
	await plays(old);
	old.isConnected = false;
	await plays(next);
	// Whoever is still known is looked at when the pointer moves.
	let looked = 0;
	old.isConnected = true;
	old.checkVisibility = () => (looked += 1);
	next.checkVisibility = () => false;
	await points();
	assert.equal(looked, 0);
});

test("a bar that somebody has closed is not brought back by a late answer", async () => {
	let [now, first] = [0, undefined];
	const answers = [new Promise((next) => (first = next))];
	const { laid, plays, points, close } = page({ answers, clock: { now: () => now } });
	await plays(new HTMLVideoElement());
	now = 60_000;
	await points();
	assert.equal(laid.length, 1);
	close();
	first();
	await points();
	assert.equal(laid.length, 1);
});

test("the bar shows the qualities of a stream, and sends the one that is chosen", async () => {
	const url = "https://a.org/s.m3u8";
	const run = async (found) => {
		const choices = ({ look, take }) => (take ? "" : look ? found : [{ url, name: "s.m3u8", size: "", many: true }]);
		const { asked, plays, own } = page({ choices });
		await plays(new HTMLVideoElement());
		await own("take").press();
		return { asked, list: own("list") };
	};
	const { asked, list } = await run(["1080p", "720p"].map((quality) => ({ url, name: quality, quality })));
	assert.deepEqual([list.hidden, list.rows.length, asked.length], [false, 2, 2]);
	await list.rows[1].press();
	assert.deepEqual([asked[2].take, asked[2].quality], [url, "720p"]);
	// With nothing to choose from it goes as it is.
	assert.equal((await run([])).asked[2].take, url);
});

test("nothing is sent when the bar was closed or the video has changed while it looked", async () => {
	const url = "https://a.org/s.m3u8";
	for (const change of [({ close }) => close(), (_, video) => (video.currentSrc = "https://a.org/next.mp4")]) {
		let answer;
		const choices = ({ look }) => (look ? new Promise((next) => (answer = next)) : [{ url, name: "s.m3u8", size: "", many: true }]);
		const [own, video] = [page({ choices }), new HTMLVideoElement()];
		await own.plays(video);
		const pressed = own.own("take").press();
		await new Promise((next) => setImmediate(next));
		change(own, video);
		answer([]);
		await pressed;
		assert.equal(own.asked.length, 2);
	}
});
