import { Door, inWords } from "./lib/door.js";
import { Found, isAt, wish } from "./lib/found.js";
import { withSecrets } from "./lib/links.js";
import { hostOf } from "./lib/rules.js";
import { load } from "./lib/settings.js";
import { storeOf } from "./lib/watch.js";
import { inOrder, progress, size, state } from "./lib/words.js";

const api = globalThis.browser ?? globalThis.chrome;
const at = (selector) => document.querySelector(selector);
/** How often the list is asked for while it can be seen. */
const BEAT = 1000;
const KINDS = { stream: "Stream", video: "Video", audio: "Music" };

const [tab] = await api.tabs.query({ active: true, currentWindow: true });
const settings = await load(api);
const door = new Door(settings);
const host = hostOf(tab?.url);

at("#settings").onclick = () => api.runtime.openOptionsPage();
at("#takes").checked = settings.takes;
at("#takes").onchange = ({ target }) => api.storage.local.set({ takes: target.checked });
at("#here").hidden = !host;
if (host) {
	at("#here span").textContent = `Leave ${host} to the browser`;
	at("#spare").checked = settings.spared.includes(host);
	at("#spare").onchange = async ({ target }) => {
		const { spared } = await load(api);
		const others = spared.filter((site) => site !== host);
		await api.storage.local.set({ spared: target.checked ? [...others, host] : others });
	};
}
for (const all of ["pause", "resume", "show"]) at(`#${all}`).onclick = () => attempt(() => door[all]()).then(refresh);

showFound(tab ? await new Found(api).of(tab.id) : []);
await refresh();
setInterval(refresh, BEAT);

/** Does it, and says so when it did not work. True when it did. */
async function attempt(work) {
	try {
		await work();
	} catch (error) {
		showTrouble(inWords(error), error.why === "key" ? "Enter the key" : undefined);
		return false;
	}
	at("#trouble").hidden = true;
	return true;
}

async function refresh() {
	if (!settings.key) {
		showTrouble("BloodLust does not know this browser yet.", "Pair them");
		return;
	}
	const fine = await attempt(async () => showRunning(await door.downloads()));
	if (!fine) at("#running").hidden = true;
}

function showTrouble(words, repair) {
	at("#trouble").hidden = false;
	at("#trouble p").textContent = repair ? words : `${words} Meanwhile the browser keeps its downloads.`;
	at("#repair").hidden = !repair;
	at("#repair").textContent = repair ?? "";
	at("#repair").onclick = () => api.runtime.openOptionsPage();
}

function showFound(found) {
	at("#found").hidden = found.length === 0;
	at("#found ul").replaceChildren(...found.map(foundRow));
}

function foundRow(one) {
	const take = element("button", "", "Download");
	take.onclick = async () => {
		take.disabled = true;
		const storeId = await storeOf(api, tab);
		// The page may have asked again since this was drawn, with a new login.
		const now = (await new Found(api).of(tab.id)).find((other) => isAt(other, one.url)) ?? one;
		const links = await withSecrets(api, [wish(now, tab.title)], { page: tab.url, storeId });
		const sent = await attempt(() => door.offer(links));
		take.disabled = sent;
		take.textContent = sent ? "Sent" : "Download";
	};
	const facts = [KINDS[one.kind], one.size === null ? "" : size(one.size)].filter(Boolean).join(", ");
	const words = element("div");
	words.append(element("div", "name", one.name || tab.title), element("small", "", facts));
	const row = element("li", "row");
	row.title = one.url;
	row.append(words, take);
	return row;
}

/** Rows stay where they are while their numbers change, so that the blades fill smoothly. */
const rows = new Map();

function showRunning(downloads) {
	const active = inOrder(downloads);
	at("#running").hidden = false;
	at("#running h2").textContent = active.length === 0 ? "Nothing to download" : "Downloads";
	for (const id of rows.keys()) {
		if (!active.some((download) => download.id === id)) {
			rows.get(id).row.remove();
			rows.delete(id);
		}
	}
	for (const download of active) {
		if (!rows.has(download.id)) rows.set(download.id, downloadRow());
		const { row, name, blade, facts } = rows.get(download.id);
		name.textContent = name.title = download.name;
		blade.value = download.size ? download.done / download.size : 0;
		blade.classList.toggle("still", download.status !== "running");
		facts[0].textContent = state(download);
		facts[1].textContent = progress(download);
		if (!row.isConnected) at("#running ul").append(row);
	}
}

function downloadRow() {
	const row = element("li");
	const name = element("div", "name");
	const blade = element("progress");
	const line = element("div", "facts");
	const facts = [element("small"), element("small")];
	line.append(...facts);
	row.append(name, blade, line);
	return { row, name, blade, facts };
}

function element(kind, name = "", text = "") {
	const made = document.createElement(kind);
	made.className = name;
	made.textContent = text;
	return made;
}
