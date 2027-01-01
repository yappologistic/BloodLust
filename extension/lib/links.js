// Links as BloodLust wants them, with what the browser would have sent along.

import { hostOf } from "./rules.js";

/** The most that BloodLust takes at once. */
const MOST = 2000;

/** No browser loads these by itself any more. */
const isFtp = (url) => URL.canParse(url ?? "") && new URL(url).protocol === "ftp:";

/** Of `{ url, name }` those that BloodLust can load, each once, and how many were `left` out. */
export function usable(wishes) {
	const known = new Map();
	for (const wish of wishes) if ((hostOf(wish.url) || isFtp(wish.url)) && !known.has(wish.url)) known.set(wish.url, wish);
	return { wishes: [...known.values()].slice(0, MOST), left: Math.max(known.size - MOST, 0) };
}

/**
 * `wishes` are `{ url, name }`, `page` is where they were found. Cookies are asked for each link by
 * itself, so that a link never carries those of another site.
 */
export async function withSecrets(api, wishes, { page = "", storeId, agent = globalThis.navigator.userAgent }) {
	return Promise.all(wishes.map(({ url, name = "", stream }) => link(api, { url, name, stream, page, storeId, agent })));
}

async function link(api, { url, name, stream, page, storeId, agent }) {
	const headers = [{ name: "User-Agent", value: agent }];
	const cookie = await cookies(api, url, storeId);
	if (cookie) headers.push({ name: "Cookie", value: cookie });
	return { url, name, page: referrer(url, page), headers, ...(stream && { stream }) };
}

async function cookies(api, url, storeId) {
	const query = storeId === undefined ? { url } : { url, storeId };
	// Without the permission for the site there are none, and the link may work all the same.
	const found = await api.cookies.getAll(query).catch(() => []);
	// Longer paths first, as browsers do it.
	const ordered = found.toSorted((one, other) => other.path.length - one.path.length);
	return ordered.map(({ name, value }) => (name ? `${name}=${value}` : value)).join("; ");
}

/** What a browser tells a server about the page before: to another site only which site it was. */
export function referrer(url, page) {
	if (!hostOf(page) || !hostOf(url)) return "";
	const [to, from] = [new URL(url), new URL(page)];
	if (from.protocol === "https:" && to.protocol === "http:") return "";
	from.hash = from.username = from.password = "";
	return from.origin === to.origin ? from.href : `${from.origin}/`;
}
